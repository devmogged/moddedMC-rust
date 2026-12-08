//! Real block registration, ordered events, and batched access to loaded worlds.

pub mod loaded_worlds;
pub mod placement;

use std::{ffi::c_void, marker::PhantomData, sync::OnceLock};

use crate::{
    Command, InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, guard, s,
};

pub use abi::{
    BlockRotation, BlockUpdate, CollisionBox, ContentEvent, EXTERNAL_NBT_CHANGED, LOADED,
    MOVED_STATE_CHANGED, NEIGHBOR_CHANGED, STATE_CHANGED, ShapeBox, StructureBounds, UNLOADED,
    UNLOADED_STATE, UPDATE_ALL, UPDATE_CLIENTS, UPDATE_FROM_NEIGHBOR_SHAPES, UPDATE_KNOWN_SHAPE,
    UPDATE_MOVED, UPDATE_NEIGHBORS, WeatherState,
};

#[derive(Clone, Copy)]
pub struct Content(
    InterfacePrefix<abi::ContentV1>,
    InterfacePrefix<abi::BlockWorldV1>,
);

#[derive(Clone, Copy)]
pub struct World<'a> {
    raw: abi::WorldRef,
    api: InterfacePrefix<abi::BlockWorldV1>,
    scope: PhantomData<&'a ()>,
}

impl abi::CollisionContext {
    /// Access the world and moving entity lent to a registered collision callback.
    ///
    /// # Safety
    /// This context must have been provided by the host and still be in its callback.
    pub unsafe fn world_and_entity(&self) -> Option<(World<'_>, crate::entities::Entity<'_>)> {
        Some((
            World::borrowed(self.world)?,
            crate::entities::Entity::borrowed(self.entity)?,
        ))
    }
}

#[cfg(test)]
mod extension_tests {
    use super::*;

    #[test]
    fn active_entity_tick_end_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::ContentV1, on_active_entity_tick_end),
        };
        let world = InterfacePrefix {
            ptr: std::ptr::null(),
            size: 0,
        };
        assert!(
            Content(api, world)
                .require_active_entity_tick_end()
                .is_err()
        );
        assert!(
            Content(
                InterfacePrefix {
                    size: size_of::<abi::ContentV1>(),
                    ..api
                },
                world,
            )
            .require_active_entity_tick_end()
            .is_ok()
        );
    }

    #[test]
    fn beacon_color_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::ContentV1, set_beacon_color),
        };
        let world = InterfacePrefix {
            ptr: std::ptr::null(),
            size: 0,
        };
        assert!(Content(api, world).require_beacon_color().is_err());
        assert!(
            Content(
                InterfacePrefix {
                    size: size_of::<abi::ContentV1>(),
                    ..api
                },
                world
            )
            .require_beacon_color()
            .is_ok()
        );
    }

    #[test]
    fn position_noise_model_tint_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::ContentV1, set_model_position_noise_tint),
        };
        let content = Content(
            api,
            InterfacePrefix {
                ptr: std::ptr::null(),
                size: 0,
            },
        );
        assert!(content.require_model_position_noise_tint().is_err());
        let current = Content(
            InterfacePrefix {
                size: size_of::<abi::ContentV1>(),
                ..api
            },
            InterfacePrefix {
                ptr: std::ptr::null(),
                size: 0,
            },
        );
        assert!(current.require_model_position_noise_tint().is_ok());
    }

    #[test]
    fn weather_and_raycast_are_unavailable_on_old_hosts() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, set_weather),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert_eq!(world.set_weather(2, 100), None);
        assert!(world.raycast([0.0; 3], [1.0; 3], None).is_none());
        assert!(!WorldExtension::WeatherControl.available(api));
        assert!(!WorldExtension::Raycast.available(api));
        assert_eq!(world.weather_state(), None);
        assert_eq!(world.raining_at(Pos { x: 0, y: 64, z: 0 }), None);
        assert_eq!(world.set_weather_state(WeatherState::default()), None);
        assert!(!WorldExtension::WeatherState.available(api));
        assert_eq!(world.signal(Pos::default(), 0), 0);
        assert!(!world.update_neighbors(Pos::default()));
        assert!(!WorldExtension::Signal.available(api));
    }

    #[test]
    fn sky_light_requires_both_appended_fields() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, sky_darken),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::SkyLight.available(api));
        assert_eq!(world.sky_light(Pos::default()), None);
        assert_eq!(world.sky_darken(), None);
        assert!(WorldExtension::SkyLight.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn blast_resistance_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, blast_resistance),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::BlastResistance.available(api));
        assert_eq!(world.blast_resistance(Pos::default()), None);
        assert!(WorldExtension::BlastResistance.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn tnt_explosion_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, tnt_explosion),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::TntExplosion.available(api));
        assert_eq!(world.tnt_explosion([0.0; 3], 2.0, true), None);
        assert!(WorldExtension::TntExplosion.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn solid_render_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, block_solid_render),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::SolidRender.available(api));
        assert_eq!(world.block_solid_render(Pos::default()), None);
        assert!(WorldExtension::SolidRender.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn falling_block_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, fall_block),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::FallingBlock.available(api));
        assert_eq!(world.fall_block(Pos::default(), 0), None);
        assert!(WorldExtension::FallingBlock.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn filtered_outline_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, filtered_outline),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::FilteredOutline.available(api));
        assert!(
            world
                .filtered_outline([0.; 3], [1.; 3], "minecraft:logs")
                .is_none()
        );
        assert!(WorldExtension::FilteredOutline.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn outline_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, outline),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::Outline.available(api));
        assert!(WorldExtension::FilteredOutline.available(api));
        assert!(world.outline([0.; 3], [1.; 3]).is_none());
        assert!(WorldExtension::Outline.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn place_block_item_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, place_block_item),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::PlaceBlockItem.available(api));
        assert!(!world.place_block_item(Pos { x: 0, y: 0, z: 0 }, 1, [0.5; 3], 0., 0., &[]));
        assert!(WorldExtension::PlaceBlockItem.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn structure_piece_query_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, has_structure_piece_at),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::StructurePieces.available(api));
        assert_eq!(world.has_structure_piece_at(Pos::default()), None);
        assert!(WorldExtension::StructurePieces.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn named_structure_piece_query_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, has_named_structure_piece_at),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::NamedStructurePieces.available(api));
        assert_eq!(
            world.has_named_structure_piece_at(Pos::default(), "minecraft:village_plains"),
            None
        );
        assert!(
            WorldExtension::NamedStructurePieces.available(InterfacePrefix {
                size: size_of::<abi::BlockWorldV1>(),
                ..api
            })
        );
    }

    #[test]
    fn safe_landing_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, safe_landing_y),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::SafeLanding.available(api));
        assert_eq!(world.safe_landing_y(0, 0), None);
        assert!(WorldExtension::SafeLanding.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn biome_water_color_requires_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, biome_water_color),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(!WorldExtension::BiomeWaterColor.available(api));
        assert_eq!(world.biome_water_color(Pos::default()), None);
        assert!(WorldExtension::BiomeWaterColor.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn batched_world_ops_gate_on_appended_prefix() {
        let old = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, has_neighbor_signal_batch),
        };
        let world = World {
            raw: std::ptr::null(),
            api: old,
            scope: PhantomData,
        };
        let mut versions = [0u64; 2];
        assert!(!world.content_entity_versions_batch(&[Pos::default(); 2], &mut versions));
        let mut signals = [0u8; 1];
        assert!(!world.has_neighbor_signal_batch(&[Pos::default(); 2], &mut signals));
        assert!(world.has_neighbor_signal_batch(&[], &mut []));
    }

    #[test]
    fn native_block_metadata_and_signs_require_complete_appended_pairs() {
        let pos = Pos::default();
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, compare_native_block_metadata),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        let metadata = BlockEntityMetadataSnapshot {
            state: 1,
            incarnation: 1,
            value: None,
        };
        assert!(!WorldExtension::NativeBlockEntityMetadata.available(api));
        assert!(world.native_block_metadata(pos, "test", "row").is_none());
        assert!(!world.compare_native_block_metadata(
            pos,
            "test",
            "row",
            &metadata,
            Some(b"value")
        ));
        let api = InterfacePrefix {
            size: std::mem::offset_of!(abi::BlockWorldV1, compare_native_sign_line),
            ..api
        };
        let world = World { api, ..world };
        let row = SignLineSnapshot {
            state: 1,
            incarnation: 1,
            raw: String::new(),
            filtered: String::new(),
        };
        assert!(WorldExtension::NativeBlockEntityMetadata.available(api));
        assert!(!WorldExtension::NativeSignLines.available(api));
        assert!(world.native_sign_line(pos, true, 0).is_none());
        assert!(!world.compare_native_sign_line(pos, true, 0, &row, "value"));
        assert!(WorldExtension::NativeSignLines.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
        let api = InterfacePrefix {
            size: std::mem::offset_of!(abi::BlockWorldV1, can_support_center),
            ..api
        };
        let world = World { api, ..world };
        assert!(!WorldExtension::SupportFaces.available(api));
        assert!(world.support_face_shape(pos, 0).is_none());
        assert!(world.center_support(pos, 0).is_none());
        assert!(world.can_support_center(pos, 0).is_none());
        assert!(WorldExtension::SupportFaces.available(InterfacePrefix {
            size: size_of::<abi::BlockWorldV1>(),
            ..api
        }));
    }

    #[test]
    fn journaled_placement_requires_its_own_appended_field() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, place_block_item_journaled),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(WorldExtension::PlaceBlockItem.available(api));
        assert!(!WorldExtension::JournaledBlockItemPlacement.available(api));
        assert!(!world.place_block_item_journaled(Pos::default(), 1, [0.5; 3], 0., 0., &[], &[]));
        assert!(
            WorldExtension::JournaledBlockItemPlacement.available(InterfacePrefix {
                size: size_of::<abi::BlockWorldV1>(),
                ..api
            })
        );
    }

    #[test]
    fn journaled_plan_preserves_the_previous_prefix() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::BlockWorldV1, place_block_item_plan_journaled),
        };
        let world = World {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(WorldExtension::JournaledBlockItemPlacement.available(api));
        assert!(!WorldExtension::JournaledBlockItemPlacementPlan.available(api));
        assert!(!world.place_block_item_plan_journaled(
            Pos::default(),
            1,
            [0.5; 3],
            0.,
            0.,
            &[],
            &[]
        ));
        assert!(
            WorldExtension::JournaledBlockItemPlacementPlan.available(InterfacePrefix {
                size: std::mem::offset_of!(abi::BlockWorldV1, min_y),
                ..api
            })
        );
        let main_prefix = InterfacePrefix {
            size: std::mem::offset_of!(abi::BlockWorldV1, min_y),
            ..api
        };
        assert!(!WorldExtension::DimensionMinimumY.available(main_prefix));
        let main_world = World {
            api: main_prefix,
            ..world
        };
        assert!(main_world.min_y().is_none());
        assert!(
            WorldExtension::DimensionMinimumY.available(InterfacePrefix {
                size: size_of::<abi::BlockWorldV1>(),
                ..api
            })
        );
    }
}

/// The state, process-local identity and complete saved NBT of a custom block entity.
#[derive(Clone, Debug)]
pub struct EntitySnapshot {
    pub state: u32,
    pub incarnation: u64,
    pub nbt: Vec<u8>,
}

/// Exact preimage of an occupied lectern, valid only for the live entity that supplied it.
pub struct LecternBookSnapshot {
    pub state: u32,
    pub incarnation: u64,
    pub page: i32,
    pub stack: Vec<u8>,
}

/// Exact value and live identity of a namespaced block entity metadata key.
#[derive(Clone, Debug)]
pub struct BlockEntityMetadataSnapshot {
    pub state: u32,
    pub incarnation: u64,
    pub value: Option<Vec<u8>>,
}

/// Raw and filtered component strings for one row on a live sign face.
#[derive(Clone, Debug)]
pub struct SignLineSnapshot {
    pub state: u32,
    pub incarnation: u64,
    pub raw: String,
    pub filtered: String,
}

pub struct Placement<'a> {
    pub world: World<'a>,
    pub state: u32,
    pub position: Pos,
    pub face: u8,
    pub sneak: bool,
    pub yaw: f32,
    pub pitch: f32,
}

pub type Place = fn(Placement<'_>) -> Option<u32>;
pub type Tick = fn(World<'_>, u64, &[ContentEvent]);
/// Receives the completed overworld game time, position, live state and incarnation.
pub type ActiveEntityTickEnd = fn(World<'_>, i64, Pos, u32, u64);
pub type RandomTick = fn(World<'_>, Pos, u32);
/// Read live world data and return an analog strength (0 to 15). Do not mutate the world.
pub type ComparatorOutput = fn(World<'_>, Pos, u32) -> u8;

pub type Replaced = fn(World<'_>, &ContentEvent);

/// A fully rolled native block drop and its pre-break snapshot.
pub struct NativeBlockDrop<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    /// Complete named-root block entity NBT, absent for blocks without one.
    pub block_entity: Option<&'a [u8]>,
    /// Complete named-root item stack NBT, including count and components.
    pub stack: &'a [u8],
}

pub enum NativeBlockLootResult {
    Keep,
    Replace(Vec<u8>),
    Discard,
}

pub type NativeBlockLoot = fn(NativeBlockDrop<'_>) -> NativeBlockLootResult;

/// Return replacement stacks for one rolled drop, or None to keep the original.
pub type ContentBlockLoot = fn(NativeBlockDrop<'_>) -> Option<Vec<Vec<u8>>>;
/// A synchronous shape update. The direction points from this block to its neighbor.
pub struct NeighborShape<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    pub neighbor_position: Pos,
    pub neighbor_state: u32,
    pub direction: u8,
}

/// Return a replacement state, or None to use the host's default shape behavior.
pub type ShapeUpdate = fn(NeighborShape<'_>) -> Option<u32>;

/// Return false if this candidate state cannot survive at the position.
pub type CanSurvive = fn(World<'_>, Pos, u32) -> bool;

/// A read-only pick-block result. Replacement bytes are one saved ItemStack.
pub enum CloneItemResult {
    Default,
    Stack(Vec<u8>),
    Empty,
}

pub type CloneItem = fn(World<'_>, Pos, u32, bool) -> CloneItemResult;

pub struct State<'a> {
    pub properties: &'a str,
    pub physical: &'a str,
    pub model: &'a str,
    pub rotating_model: &'a str,
    pub x: i16,
    pub y: i16,
    pub orientation: [f32; 4],
    pub shape: &'a [ShapeBox],
}

/// Block world functions added after the first ABI 1 release. Require the ones a mod uses in
/// `Mod::start`, so an older server skips the mod instead of running it without them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldExtension {
    NeighborSignal,
    Destroy,
    FaceSturdy,
    CollisionShape,
    DescribeState,
    FluidId,
    BlockEntities,
    BlockDrops,
    /// `day_time`, `destroy_speed`, `can_survive` and `block_item`.
    Survival,
    /// `World::dimension_id`.
    Dimension,
    Weather,
    BestNeighborSignal,
    RawBrightness,
    BlockTransformer,
    RedstoneConductor,
    PlayerActorBlockDrops,
    ChestObstruction,
    ContentEntityTransaction,
    GameTime,
    ContentEntityReplacement,
    NeighborShapes,
    /// `in_biome`, `surface_height` and `can_see_sky`.
    Surface,
    WeatherControl,
    Raycast,
    WeatherState,
    RainExposure,
    /// `signal` and `update_neighbors`.
    Signal,
    CompareState,
    ReplaceForEntity,
    LightningInteraction,
    BlockSolid,
    MonsterSpawnDark,
    PlayingJukebox,
    DoorOpen,
    MovementProperties,
    /// Separate raw sky channel and world darkening.
    SkyLight,
    BlastResistance,
    TntExplosion,
    FallingBlock,
    FallingBlockUpward,
    FilteredOutline,
    BiomeWaterColor,
    MobExplosion,
    Bonemeal,
    StructurePieces,
    NamedStructurePieces,
    StructureBounds,
    BiomeSections,
    SafeLanding,
    SolidRender,
    EntityBlockBreak,
    ContentEntityArchiveWrite,
    ContentEntityArchiveTransaction,
    ContentEntityReplacementArchiveTransaction,
    LecternBooks,
    /// Current difficulty, generator sea level and native block occlusion.
    MobWorldQueries,
    LoadedSafeLanding,
    CompareTransition,
    ComparatorOutputUpdate,
    Outline,
    NativeBlockEntityMetadata,
    NativeSignLines,
    PlaceBlockItem,
    JournaledBlockItemPlacement,
    JournaledBlockItemPlacementPlan,
    DimensionMinimumY,
    LoadedSafeLandingNear,
    Random,
    SupportFaces,
    HarvestReplant,
    RandomDistributions,
    OutlineWithFluids,
    ClipColliders,
    LocalRain,
    BeehiveHarvest,
    NoiseColumnTop,
    GenerationSeed,
    LocalSnow,
    RingBell,
}

/// The result of checking an already loaded column for a nearby landing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SafeLanding {
    Unavailable,
    Unsafe,
    StandingAt(i32),
}

/// The world's current Minecraft difficulty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difficulty {
    Peaceful,
    Easy,
    Normal,
    Hard,
}

impl WorldExtension {
    const fn field(self) -> (usize, &'static str) {
        match self {
            Self::NeighborSignal => (
                std::mem::offset_of!(abi::BlockWorldV1, has_neighbor_signal),
                "moddedmc:block_world.has_neighbor_signal",
            ),
            Self::Destroy => (
                std::mem::offset_of!(abi::BlockWorldV1, destroy),
                "moddedmc:block_world.destroy",
            ),
            Self::FaceSturdy => (
                std::mem::offset_of!(abi::BlockWorldV1, face_sturdy),
                "moddedmc:block_world.face_sturdy",
            ),
            Self::CollisionShape => (
                std::mem::offset_of!(abi::BlockWorldV1, collision_shape),
                "moddedmc:block_world.collision_shape",
            ),
            Self::DescribeState => (
                std::mem::offset_of!(abi::BlockWorldV1, describe_state),
                "moddedmc:block_world.describe_state",
            ),
            Self::FluidId => (
                std::mem::offset_of!(abi::BlockWorldV1, fluid_id),
                "moddedmc:block_world.fluid_id",
            ),
            Self::BlockDrops => (
                std::mem::offset_of!(abi::BlockWorldV1, block_drops),
                "moddedmc:block_world.block_drops",
            ),
            Self::BlockEntities => (
                std::mem::offset_of!(abi::BlockWorldV1, restore_block_entity),
                "moddedmc:block_world.restore_block_entity",
            ),
            Self::BestNeighborSignal => (
                std::mem::offset_of!(abi::BlockWorldV1, best_neighbor_signal),
                "moddedmc:block_world.best_neighbor_signal",
            ),
            Self::PlayerActorBlockDrops => (
                std::mem::offset_of!(abi::BlockWorldV1, block_drops_with_player_actor),
                "moddedmc:block_world.block_drops_with_player_actor",
            ),
            Self::RedstoneConductor => (
                std::mem::offset_of!(abi::BlockWorldV1, redstone_conductor),
                "moddedmc:block_world.redstone_conductor",
            ),
            Self::BlockTransformer => (
                std::mem::offset_of!(abi::BlockWorldV1, apply_block_transformer),
                "moddedmc:block_world.apply_block_transformer",
            ),
            Self::RawBrightness => (
                std::mem::offset_of!(abi::BlockWorldV1, raw_brightness),
                "moddedmc:block_world.raw_brightness",
            ),
            Self::Weather => (
                std::mem::offset_of!(abi::BlockWorldV1, is_thundering),
                "moddedmc:block_world.is_thundering",
            ),
            Self::Survival => (
                std::mem::offset_of!(abi::BlockWorldV1, block_item),
                "moddedmc:block_world.block_item",
            ),
            Self::Surface => (
                std::mem::offset_of!(abi::BlockWorldV1, can_see_sky),
                "moddedmc:block_world.surface",
            ),
            Self::Dimension => (
                std::mem::offset_of!(abi::BlockWorldV1, dimension_id),
                "moddedmc:block_world.dimension_id",
            ),
            Self::NeighborShapes => (
                std::mem::offset_of!(abi::BlockWorldV1, write_with_neighbor_shapes),
                "moddedmc:block_world.write_with_neighbor_shapes",
            ),
            Self::ChestObstruction => (
                std::mem::offset_of!(abi::BlockWorldV1, chest_blocked),
                "moddedmc:block_world.chest_blocked",
            ),
            Self::ContentEntityTransaction => (
                std::mem::offset_of!(abi::BlockWorldV1, compare_content_entity),
                "moddedmc:block_world.compare_content_entity",
            ),
            Self::GameTime => (
                std::mem::offset_of!(abi::BlockWorldV1, game_time),
                "moddedmc:block_world.game_time",
            ),
            Self::ContentEntityReplacement => (
                std::mem::offset_of!(abi::BlockWorldV1, compare_replace_content_entity),
                "moddedmc:block_world.compare_replace_content_entity",
            ),
            Self::WeatherControl => (
                std::mem::offset_of!(abi::BlockWorldV1, set_weather),
                "moddedmc:block_world.set_weather",
            ),
            Self::Raycast => (
                std::mem::offset_of!(abi::BlockWorldV1, raycast),
                "moddedmc:block_world.raycast",
            ),
            Self::RainExposure => (
                std::mem::offset_of!(abi::BlockWorldV1, raining_at),
                "moddedmc:block_world.raining_at",
            ),
            Self::WeatherState => (
                std::mem::offset_of!(abi::BlockWorldV1, set_weather_state),
                "moddedmc:block_world.set_weather_state",
            ),
            Self::Signal => (
                std::mem::offset_of!(abi::BlockWorldV1, update_neighbors),
                "moddedmc:block_world.update_neighbors",
            ),
            Self::ReplaceForEntity => (
                std::mem::offset_of!(abi::BlockWorldV1, replace_for_entity),
                "moddedmc:block_world.replace_for_entity",
            ),
            Self::CompareState => (
                std::mem::offset_of!(abi::BlockWorldV1, compare_state),
                "moddedmc:block_world.compare_state",
            ),
            Self::LightningInteraction => (
                std::mem::offset_of!(abi::BlockWorldV1, lightning_interact),
                "moddedmc:block_world.lightning_interact",
            ),
            Self::BlockSolid => (
                std::mem::offset_of!(abi::BlockWorldV1, block_solid),
                "moddedmc:block_world.block_solid",
            ),
            Self::MonsterSpawnDark => (
                std::mem::offset_of!(abi::BlockWorldV1, monster_spawn_dark),
                "moddedmc:block_world.monster_spawn_dark",
            ),
            Self::DoorOpen => (
                std::mem::offset_of!(abi::BlockWorldV1, set_door_open),
                "moddedmc:block_world.set_door_open",
            ),
            Self::PlayingJukebox => (
                std::mem::offset_of!(abi::BlockWorldV1, playing_jukebox_nearby),
                "moddedmc:block_world.playing_jukebox_nearby",
            ),
            Self::MovementProperties => (
                std::mem::offset_of!(abi::BlockWorldV1, block_movement_properties),
                "moddedmc:block_world.block_movement_properties",
            ),
            Self::SkyLight => (
                std::mem::offset_of!(abi::BlockWorldV1, sky_darken),
                "moddedmc:block_world.sky_light",
            ),
            Self::BlastResistance => (
                std::mem::offset_of!(abi::BlockWorldV1, blast_resistance),
                "moddedmc:block_world.blast_resistance",
            ),
            Self::TntExplosion => (
                std::mem::offset_of!(abi::BlockWorldV1, tnt_explosion),
                "moddedmc:block_world.tnt_explosion",
            ),
            Self::FallingBlock => (
                std::mem::offset_of!(abi::BlockWorldV1, fall_block),
                "moddedmc:block_world.fall_block",
            ),
            Self::FallingBlockUpward => (
                std::mem::offset_of!(abi::BlockWorldV1, fall_block_upward),
                "moddedmc:block_world.fall_block_upward",
            ),
            Self::FilteredOutline => (
                std::mem::offset_of!(abi::BlockWorldV1, filtered_outline),
                "moddedmc:block_world.filtered_outline",
            ),
            Self::BiomeWaterColor => (
                std::mem::offset_of!(abi::BlockWorldV1, biome_water_color),
                "moddedmc:block_world.biome_water_color",
            ),
            Self::MobExplosion => (
                std::mem::offset_of!(abi::BlockWorldV1, mob_explosion_from),
                "moddedmc:block_world.mob_explosion_from",
            ),
            Self::Bonemeal => (
                std::mem::offset_of!(abi::BlockWorldV1, bonemeal),
                "moddedmc:block_world.bonemeal",
            ),
            Self::StructurePieces => (
                std::mem::offset_of!(abi::BlockWorldV1, has_structure_piece_at),
                "moddedmc:block_world.has_structure_piece_at",
            ),
            Self::NamedStructurePieces => (
                std::mem::offset_of!(abi::BlockWorldV1, has_named_structure_piece_at),
                "moddedmc:block_world.has_named_structure_piece_at",
            ),
            Self::StructureBounds => (
                std::mem::offset_of!(abi::BlockWorldV1, structure_bounds_at),
                "moddedmc:block_world.structure_bounds_at",
            ),
            Self::BiomeSections => (
                std::mem::offset_of!(abi::BlockWorldV1, set_biome_section),
                "moddedmc:block_world.set_biome_section",
            ),
            Self::SafeLanding => (
                std::mem::offset_of!(abi::BlockWorldV1, safe_landing_y),
                "moddedmc:block_world.safe_landing_y",
            ),
            Self::HarvestReplant => (
                std::mem::offset_of!(abi::BlockWorldV1, harvest_replant),
                "moddedmc:block_world.harvest_replant",
            ),
            Self::ClipColliders => (
                std::mem::offset_of!(abi::BlockWorldV1, clip_colliders),
                "moddedmc:block_world.clip_colliders",
            ),
            Self::LocalRain => (
                std::mem::offset_of!(abi::BlockWorldV1, raining_at),
                "moddedmc:block_world.raining_at",
            ),
            Self::BeehiveHarvest => (
                std::mem::offset_of!(abi::BlockWorldV1, harvest_beehive),
                "moddedmc:block_world.harvest_beehive",
            ),
            Self::NoiseColumnTop => (
                std::mem::offset_of!(abi::BlockWorldV1, noise_column_top),
                "moddedmc:block_world.noise_column_top",
            ),
            Self::GenerationSeed => (
                std::mem::offset_of!(abi::BlockWorldV1, generation_seed),
                "moddedmc:block_world.generation_seed",
            ),
            Self::LocalSnow => (
                std::mem::offset_of!(abi::BlockWorldV1, snowing_at),
                "moddedmc:block_world.snowing_at",
            ),
            Self::RingBell => (
                std::mem::offset_of!(abi::BlockWorldV1, ring_bell),
                "moddedmc:block_world.ring_bell",
            ),
            Self::LoadedSafeLandingNear => (
                std::mem::offset_of!(abi::BlockWorldV1, safe_landing_near_loaded),
                "moddedmc:block_world.safe_landing_near_loaded",
            ),
            Self::LoadedSafeLanding => (
                std::mem::offset_of!(abi::BlockWorldV1, safe_landing_y_loaded),
                "moddedmc:block_world.safe_landing_y_loaded",
            ),
            Self::SolidRender => (
                std::mem::offset_of!(abi::BlockWorldV1, block_solid_render),
                "moddedmc:block_world.block_solid_render",
            ),
            Self::EntityBlockBreak => (
                std::mem::offset_of!(abi::BlockWorldV1, break_block_as_entity),
                "moddedmc:block_world.break_block_as_entity",
            ),
            Self::ContentEntityArchiveWrite => (
                std::mem::offset_of!(abi::BlockWorldV1, write_entity_archive),
                "moddedmc:block_world.write_entity_archive",
            ),
            Self::ContentEntityArchiveTransaction => (
                std::mem::offset_of!(abi::BlockWorldV1, compare_content_entity_archive),
                "moddedmc:block_world.compare_content_entity_archive",
            ),
            Self::ContentEntityReplacementArchiveTransaction => (
                std::mem::offset_of!(abi::BlockWorldV1, compare_replace_content_entity_archive),
                "moddedmc:block_world.compare_replace_content_entity_archive",
            ),
            Self::ComparatorOutputUpdate => (
                std::mem::offset_of!(abi::BlockWorldV1, update_comparator_output),
                "moddedmc:block_world.update_comparator_output",
            ),
            Self::OutlineWithFluids => (
                std::mem::offset_of!(abi::BlockWorldV1, outline_with_fluids),
                "moddedmc:block_world.outline_with_fluids",
            ),
            Self::Outline => (
                std::mem::offset_of!(abi::BlockWorldV1, outline),
                "moddedmc:block_world.outline",
            ),
            Self::NativeBlockEntityMetadata => (
                std::mem::offset_of!(abi::BlockWorldV1, compare_native_block_metadata),
                "moddedmc:block_world.compare_native_block_metadata",
            ),
            Self::NativeSignLines => (
                std::mem::offset_of!(abi::BlockWorldV1, compare_native_sign_line),
                "moddedmc:block_world.compare_native_sign_line",
            ),
            Self::PlaceBlockItem => (
                std::mem::offset_of!(abi::BlockWorldV1, place_block_item),
                "moddedmc:block_world.place_block_item",
            ),
            Self::JournaledBlockItemPlacement => (
                std::mem::offset_of!(abi::BlockWorldV1, place_block_item_journaled),
                "moddedmc:block_world.place_block_item_journaled",
            ),
            Self::JournaledBlockItemPlacementPlan => (
                std::mem::offset_of!(abi::BlockWorldV1, place_block_item_plan_journaled),
                "moddedmc:block_world.place_block_item_plan_journaled",
            ),
            Self::Random => (
                std::mem::offset_of!(abi::BlockWorldV1, random_double),
                "moddedmc:block_world.random_double",
            ),
            Self::RandomDistributions => (
                std::mem::offset_of!(abi::BlockWorldV1, random_gaussian),
                "moddedmc:block_world.random_gaussian",
            ),
            Self::DimensionMinimumY => (
                std::mem::offset_of!(abi::BlockWorldV1, min_y),
                "moddedmc:block_world.min_y",
            ),
            Self::SupportFaces => (
                std::mem::offset_of!(abi::BlockWorldV1, can_support_center),
                "moddedmc:block_world.support_faces",
            ),
            Self::MobWorldQueries => (
                std::mem::offset_of!(abi::BlockWorldV1, block_can_occlude),
                "moddedmc:block_world.block_can_occlude",
            ),
            Self::LecternBooks => (
                std::mem::offset_of!(abi::BlockWorldV1, compare_lectern_book),
                "moddedmc:block_world.compare_lectern_book",
            ),
            Self::CompareTransition => (
                std::mem::offset_of!(abi::BlockWorldV1, compare_transition),
                "moddedmc:block_world.compare_transition",
            ),
        }
    }

    const fn available(self, api: InterfacePrefix<abi::BlockWorldV1>) -> bool {
        api.size >= self.field().0 + size_of::<usize>()
    }
}

pub struct Block<'a> {
    pub id: &'a str,
    pub display_name: &'a str,
    pub entity: &'a str,
    pub item_model: &'a str,
    pub states: &'a [State<'a>],
}

/// Mining, sound and map settings copied from a vanilla block.
pub struct BlockMaterial<'a> {
    pub template: &'a str,
    pub hardness: Option<f32>,
    pub map_color: Option<&'a str>,
}

static WORLD_TABLE: OnceLock<InterfacePrefix<abi::BlockWorldV1>> = OnceLock::new();
static TICK: OnceLock<Tick> = OnceLock::new();
static ACTIVE_ENTITY_TICK_END: OnceLock<ActiveEntityTickEnd> = OnceLock::new();
static RANDOM_TICK: OnceLock<RandomTick> = OnceLock::new();
static COMPARATOR_OUTPUT: OnceLock<ComparatorOutput> = OnceLock::new();
static REPLACED: OnceLock<Replaced> = OnceLock::new();
static CONTENT_BLOCK_LOOT: OnceLock<ContentBlockLoot> = OnceLock::new();
static NATIVE_BLOCK_LOOT: OnceLock<NativeBlockLoot> = OnceLock::new();
static NEIGHBOR_SHAPE: OnceLock<ShapeUpdate> = OnceLock::new();
static CAN_SURVIVE: OnceLock<CanSurvive> = OnceLock::new();
static CLONE_ITEM: OnceLock<CloneItem> = OnceLock::new();
static PLACE: OnceLock<Place> = OnceLock::new();

pub fn require() -> Result<Content, InterfaceUnavailable> {
    // SAFETY: each table is read using its published type and version.
    let (content, world) = unsafe {
        (
            InterfacePrefix::require(abi::CONTENT, 1, abi::CONTENT_V1_BASE_SIZE)?,
            InterfacePrefix::require(abi::BLOCK_WORLD, 1, abi::BLOCK_WORLD_V1_BASE_SIZE)?,
        )
    };
    let _ = WORLD_TABLE.set(world);
    Ok(Content(content, world))
}

unsafe extern "C" fn place(args: *const abi::Placement) -> u32 {
    guard("content placement", UNLOADED_STATE, || {
        let Some((&api, callback)) = WORLD_TABLE.get().zip(PLACE.get()) else {
            return UNLOADED_STATE;
        };
        // SAFETY: host passes a live placement and world for this callback.
        let args = unsafe { &*args };
        callback(Placement {
            world: World {
                raw: args.world,
                api,
                scope: PhantomData,
            },
            state: args.state,
            position: args.position,
            face: args.face,
            sneak: args.sneak,
            yaw: args.yaw,
            pitch: args.pitch,
        })
        .unwrap_or(UNLOADED_STATE)
    })
}

unsafe extern "C" fn random_tick(raw: abi::WorldRef, pos: Pos, state: u32) {
    guard("content random tick", (), || {
        if let Some((&api, callback)) = WORLD_TABLE.get().zip(RANDOM_TICK.get()) {
            callback(
                World {
                    raw,
                    api,
                    scope: PhantomData,
                },
                pos,
                state,
            );
        }
    });
}

unsafe extern "C" fn active_entity_tick_end(
    raw: abi::WorldRef,
    game_time: i64,
    pos: Pos,
    state: u32,
    incarnation: u64,
) {
    guard("active content entity tick end", (), || {
        if let Some((world, callback)) = World::borrowed(raw).zip(ACTIVE_ENTITY_TICK_END.get()) {
            callback(world, game_time, pos, state, incarnation);
        }
    });
}

unsafe extern "C" fn comparator_output(raw: abi::WorldRef, pos: Pos, state: u32) -> u8 {
    guard("content comparator output", 0, || {
        World::borrowed(raw)
            .zip(COMPARATOR_OUTPUT.get())
            .map_or(0, |(world, callback)| callback(world, pos, state).min(15))
    })
}

unsafe extern "C" fn native_block_loot(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    block_entity: abi::Str,
    stack: abi::Str,
    out: abi::Sink,
) -> u8 {
    guard("native block loot", 0, || {
        let Some((world, callback)) = World::borrowed(raw).zip(NATIVE_BLOCK_LOOT.get()) else {
            return 0;
        };
        // SAFETY: both NBT inputs are borrowed for this synchronous call.
        let (entity, stack) = unsafe { (block_entity.bytes(), stack.bytes()) };
        match callback(NativeBlockDrop {
            world,
            position,
            state,
            block_entity: (!entity.is_empty()).then_some(entity),
            stack,
        }) {
            NativeBlockLootResult::Keep => 0,
            NativeBlockLootResult::Replace(bytes) => {
                // SAFETY: the host copies the replacement before returning.
                unsafe { (out.put)(out.ctx, 0, abi::Str::new(&bytes)) };
                1
            }
            NativeBlockLootResult::Discard => 2,
        }
    })
}

unsafe extern "C" fn content_block_loot(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    block_entity: abi::Str,
    stack: abi::Str,
    out: abi::Sink,
) -> bool {
    guard("content block loot", false, || {
        let Some((world, callback)) = World::borrowed(raw).zip(CONTENT_BLOCK_LOOT.get()) else {
            return false;
        };
        // SAFETY: the host lends both inputs for this call.
        let (entity, stack) = unsafe { (block_entity.bytes(), stack.bytes()) };
        let Some(stacks) = callback(NativeBlockDrop {
            world,
            position,
            state,
            block_entity: (!entity.is_empty()).then_some(entity),
            stack,
        }) else {
            return false;
        };
        for (index, stack) in stacks.iter().enumerate() {
            // SAFETY: the host copies each replacement synchronously.
            unsafe { (out.put)(out.ctx, index as u64, abi::Str::new(stack)) };
        }
        true
    })
}

unsafe extern "C" fn replaced(world: abi::WorldRef, event: *const ContentEvent) {
    guard("content replacement", (), || {
        let Some((&api, callback)) = WORLD_TABLE.get().zip(REPLACED.get()) else {
            return;
        };
        // SAFETY: host borrows the world and event for the callback.
        callback(
            World {
                raw: world,
                api,
                scope: PhantomData,
            },
            unsafe { &*event },
        );
    });
}

unsafe extern "C" fn neighbor_shape(query: *const abi::NeighborShape) -> u32 {
    guard("content neighbor shape", UNLOADED_STATE, || {
        let Some((&api, callback)) = WORLD_TABLE.get().zip(NEIGHBOR_SHAPE.get()) else {
            return UNLOADED_STATE;
        };
        // SAFETY: the host borrows the query and world for this synchronous call.
        let query = unsafe { &*query };
        callback(NeighborShape {
            world: World {
                raw: query.world,
                api,
                scope: PhantomData,
            },
            position: query.position,
            state: query.state,
            neighbor_position: query.neighbor_position,
            neighbor_state: query.neighbor_state,
            direction: query.direction,
        })
        .unwrap_or(UNLOADED_STATE)
    })
}

unsafe extern "C" fn can_survive(raw: abi::WorldRef, pos: Pos, state: u32) -> bool {
    guard("content survival", true, || {
        World::borrowed(raw)
            .zip(CAN_SURVIVE.get())
            .is_none_or(|(world, callback)| callback(world, pos, state))
    })
}

unsafe extern "C" fn clone_item(
    raw: abi::WorldRef,
    pos: Pos,
    state: u32,
    include_data: bool,
    out: abi::Sink,
) -> u8 {
    guard("content clone item", 2, || {
        let Some((world, callback)) = World::borrowed(raw).zip(CLONE_ITEM.get()) else {
            return 2;
        };
        match callback(world, pos, state, include_data) {
            CloneItemResult::Default => 0,
            CloneItemResult::Stack(bytes) => {
                // SAFETY: the sink and bytes are borrowed for this synchronous call.
                unsafe { (out.put)(out.ctx, 0, abi::Str::new(&bytes)) };
                1
            }
            CloneItemResult::Empty => 2,
        }
    })
}

unsafe extern "C" fn tick(
    world: abi::WorldRef,
    time: u64,
    events: *const ContentEvent,
    count: usize,
) {
    guard("content tick", (), || {
        let Some((&api, callback)) = WORLD_TABLE.get().zip(TICK.get()) else {
            return;
        };
        // SAFETY: the event slice and world are live for this callback.
        let events = unsafe { std::slice::from_raw_parts(events, count) };
        callback(
            World {
                raw: world,
                api,
                scope: PhantomData,
            },
            time,
            events,
        );
    });
}

impl Content {
    pub fn require_extension(self, extension: WorldExtension) -> Result<(), InterfaceUnavailable> {
        if extension.available(self.1) {
            Ok(())
        } else {
            Err(InterfaceUnavailable {
                name: extension.field().1,
                version: 1,
            })
        }
    }

    pub fn require_block_entityless(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_block_entityless))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_block_entityless",
                version: 1,
            })
    }

    /// Suppress the implicit entity of a block that has no per-position data.
    pub fn set_block_entityless(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_block_entityless))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field exists and the token and ID are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_block_entityless).read())(reg.reg, s(id))
        })
    }

    pub fn require_sign_pairs(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_sign_pair))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_sign_pair",
                version: 1,
            })
    }

    /// Bind registered standing and wall forms with matching sign entity types.
    pub fn set_sign_pair(
        self,
        reg: &mut Registry<'_>,
        sign: &str,
        wall: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_sign_pair))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the table field exists, and the registration and IDs are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_sign_pair).read())(reg.reg, s(sign), s(wall))
        })
    }

    pub fn add_block(
        self,
        reg: &mut Registry<'_>,
        block: &Block<'_>,
        placement: Option<Place>,
    ) -> Result<(), RegistrationError> {
        if let Some(callback) = placement {
            let registered = PLACE.get_or_init(|| callback);
            if !std::ptr::fn_addr_eq(*registered, callback) {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
        let states: Vec<_> = block
            .states
            .iter()
            .map(|state| abi::StateDefinition {
                properties: s(state.properties),
                physical: s(state.physical),
                model: s(state.model),
                rotating_model: s(state.rotating_model),
                x: state.x,
                y: state.y,
                orientation: state.orientation,
                shape: state.shape.as_ptr(),
                shape_count: state.shape.len(),
            })
            .collect();
        let def = abi::ContentBlockDefinition {
            id: s(block.id),
            display_name: s(block.display_name),
            entity: s(block.entity),
            item_model: s(block.item_model),
            states: states.as_ptr(),
            count: states.len(),
            on_place: placement.map(|_| place as abi::ContentPlacement),
        };
        // SAFETY: registration and borrowed definitions are live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add_block).read())(reg.reg, &def)
        })
    }

    pub fn require_comparator_output(self) -> Result<(), InterfaceUnavailable> {
        if self.0.size < std::mem::offset_of!(abi::ContentV1, on_random_tick) {
            return Err(InterfaceUnavailable {
                name: "moddedmc:content.set_comparator_output",
                version: 1,
            });
        }
        Ok(())
    }

    /// Register a comparator strength (0 to 15) after adding the block with an exact state selector.
    pub fn set_comparator_output(
        self,
        reg: &mut Registry<'_>,
        selector: &str,
        strength: u8,
    ) -> Result<(), RegistrationError> {
        self.require_comparator_output()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the table includes the function and both arguments are live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).set_comparator_output).read())(
                reg.reg,
                s(selector),
                strength,
            )
        })
    }

    /// Require live comparator queries and comparator invalidation.
    pub fn require_dynamic_comparator_output(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, on_comparator_output))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.on_comparator_output",
                version: 1,
            })?;
        self.require_extension(WorldExtension::ComparatorOutputUpdate)
    }

    /// Register one read-only query for the listed blocks, after adding them.
    /// The callback receives the exact native state and position on every comparator read.
    pub fn on_comparator_output(
        self,
        reg: &mut Registry<'_>,
        blocks: &[&str],
        callback: ComparatorOutput,
    ) -> Result<(), RegistrationError> {
        self.require_dynamic_comparator_output()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        COMPARATOR_OUTPUT
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the table field is size checked and registration is live.
            RegistrationError::from_code(unsafe {
                ((&raw const (*self.0.ptr).on_comparator_output).read())(
                    reg.reg,
                    s(block),
                    comparator_output,
                )
            })?;
        }
        Ok(())
    }

    pub fn on_tick(self, reg: &mut Registry<'_>, callback: Tick) -> Result<(), RegistrationError> {
        TICK.set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: live registration and a callback defined for the life of the mod.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_tick).read())(reg.reg, tick)
        })
    }

    /// Require the opt-in external block entity NBT notification extension.
    pub fn require_external_nbt_events(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ContentV1,
                on_tick_with_external_nbt
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.on_tick_with_external_nbt",
                version: 1,
            })
    }

    /// Register the normal content tick with external NBT invalidations for owned
    /// blocks. On `EXTERNAL_NBT_CHANGED`, refresh the current entity snapshot;
    /// earlier edits superseded before delivery are omitted. Normal SDK writes
    /// and unchanged external edits do not emit this event.
    pub fn on_tick_with_external_nbt(
        self,
        reg: &mut Registry<'_>,
        callback: Tick,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::ContentV1,
                on_tick_with_external_nbt
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        TICK.set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the field is size checked and the registration is borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_tick_with_external_nbt).read())(reg.reg, tick)
        })
    }

    /// Require serial post-simulation ticks for active content block entities.
    pub fn require_active_entity_tick_end(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ContentV1,
                on_active_entity_tick_end
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.on_active_entity_tick_end",
                version: 1,
            })
    }

    /// Register one callback for the listed staged blocks. It runs once for each
    /// still-live entity in an active chunk after a real simulation tick.
    /// Match a fresh snapshot to the given state and incarnation before editing it.
    pub fn on_active_entity_tick_end(
        self,
        reg: &mut Registry<'_>,
        blocks: &[&str],
        callback: ActiveEntityTickEnd,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::ContentV1,
                on_active_entity_tick_end
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        ACTIVE_ENTITY_TICK_END
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the field is size checked and the registration and block ID are borrowed.
            RegistrationError::from_code(unsafe {
                ((&raw const (*api).on_active_entity_tick_end).read())(
                    reg.reg,
                    s(block),
                    active_entity_tick_end,
                )
            })?;
        }
        Ok(())
    }

    pub fn require_random_tick(self) -> Result<(), InterfaceUnavailable> {
        if self.0.size < std::mem::offset_of!(abi::ContentV1, on_random_tick) + size_of::<usize>() {
            return Err(InterfaceUnavailable {
                name: "moddedmc:content.on_random_tick",
                version: 1,
            });
        }
        Ok(())
    }

    /// Enable scheduler-selected random ticks for these blocks already staged by this mod.
    /// Random ticks are delivered in order after world workers have joined.
    pub fn on_random_tick(
        self,
        reg: &mut Registry<'_>,
        blocks: &[&str],
        callback: RandomTick,
    ) -> Result<(), RegistrationError> {
        self.require_random_tick()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        RANDOM_TICK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: this field is size-checked and the registration and name are borrowed.
            RegistrationError::from_code(unsafe {
                ((&raw const (*self.0.ptr).on_random_tick).read())(reg.reg, s(block), random_tick)
            })?;
        }
        Ok(())
    }

    /// Require the append-only native block loot callback before registering it.
    pub fn require_native_block_loot(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, on_native_block_loot))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.on_native_block_loot",
                version: 1,
            })
    }

    /// Transform real drops after vanilla conditions and item components are applied.
    /// The callback must not mutate the breaking block or reenter loot generation.
    pub fn on_native_block_loot(
        self,
        reg: &mut Registry<'_>,
        callback: NativeBlockLoot,
    ) -> Result<(), RegistrationError> {
        self.require_native_block_loot()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        NATIVE_BLOCK_LOOT
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table field is size checked, registration is live, and the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_native_block_loot).read())(reg.reg, native_block_loot)
        })
    }

    pub fn require_content_block_loot(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, on_content_block_loot))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.on_content_block_loot",
                version: 1,
            })
    }

    /// Replace a rolled drop from a block owned by this mod. The callback is read-only.
    pub fn on_content_block_loot(
        self,
        reg: &mut Registry<'_>,
        callback: ContentBlockLoot,
    ) -> Result<(), RegistrationError> {
        self.require_content_block_loot()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        CONTENT_BLOCK_LOOT
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the extension is size checked and the callback and registration are valid.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_content_block_loot).read())(reg.reg, content_block_loot)
        })
    }

    pub fn require_block_material(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_block_material))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_block_material",
                version: 1,
            })
    }

    /// Require support for custom beacon beam colors.
    pub fn require_beacon_color(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_beacon_color))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_beacon_color",
                version: 1,
            })
    }

    /// Give a staged native block or exact state selector a beacon beam color (0xRRGGBB).
    /// A bare block id applies to every state.
    pub fn set_beacon_color(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        rgb: u32,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_beacon_color))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is size checked and the registration and id are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_beacon_color).read())(reg.reg, s(id), rgb)
        })
    }

    /// Evaluate the player's breeding criteria for the supplied parent and child types.
    pub fn require_bred_animals(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, trigger_bred_animals))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.trigger_bred_animals",
                version: 1,
            })
    }

    /// Evaluate the player's breeding criteria for the supplied parent and child types.
    pub fn trigger_bred_animals(
        self,
        player: crate::entities::Entity<'_>,
        parent: &str,
        partner: &str,
        child: Option<&str>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, trigger_bred_animals))
        else {
            return false;
        };
        // SAFETY: the field is size checked; the entity and strings are borrowed for this call.
        unsafe {
            ((&raw const (*api).trigger_bred_animals).read())(
                player.raw(),
                s(parent),
                s(partner),
                s(child.unwrap_or_default()),
            )
        }
    }

    /// Require breeding criteria with live participant context.
    pub fn require_bred_entities(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, trigger_bred_entities))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.trigger_bred_entities",
                version: 1,
            })
    }

    /// Evaluate breeding criteria with two adults and an optional live juvenile.
    pub fn trigger_bred_entities(
        self,
        player: crate::entities::Entity<'_>,
        parent: crate::entities::Entity<'_>,
        partner: crate::entities::Entity<'_>,
        child: Option<crate::entities::Entity<'_>>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, trigger_bred_entities))
        else {
            return false;
        };
        // SAFETY: the table slot is size checked and all handles are borrowed for the call.
        unsafe {
            ((&raw const (*api).trigger_bred_entities).read())(
                player.raw(),
                parent.raw(),
                partner.raw(),
                child.map_or(std::ptr::null(), |child| child.raw()),
            )
        }
    }

    /// Require model tint registration before staging blocks.
    pub fn require_model_tint(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_model_tint))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_model_tint",
                version: 1,
            })
    }

    /// Register a model tint index. Colors are 0xRRGGBB. Kind selects a fixed color
    /// (0), biome grass (1), biome foliage (2), or biome water (3).
    pub fn set_model_tint(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        index: u8,
        kind: u8,
        rgb: u32,
        item_rgb: u32,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_model_tint))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is size checked and the registration and id are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_model_tint).read())(reg.reg, s(id), index, kind, rgb, item_rgb)
        })
    }

    /// Require declarative position-noise model tints before registering content.
    pub fn require_model_position_noise_tint(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ContentV1,
                set_model_position_noise_tint
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_model_position_noise_tint",
                version: 1,
            })
    }

    /// Register a model tint derived from seeded multi-octave simplex noise and HSB values.
    /// Octaves must be strictly increasing; the host validates all ranges before accepting it.
    pub fn set_model_position_noise_tint(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        index: u8,
        definition: &abi::ContentModelPositionNoiseTint,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::ContentV1,
                set_model_position_noise_tint
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is size checked; registration, identifier and definition are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_model_position_noise_tint).read())(
                reg.reg,
                s(id),
                index,
                definition,
            )
        })
    }

    /// Require glass-like native rendering before registering content.
    pub fn require_glass_render(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_glass_render))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_glass_render",
                version: 1,
            })
    }

    /// Use cutout (false) or translucent (true) glass rendering for a staged block.
    pub fn set_glass_render(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        translucent: bool,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_glass_render))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field is size checked; registration and id are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_glass_render).read())(reg.reg, s(id), u8::from(translucent))
        })
    }

    pub fn require_state_shapes(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_state_shapes))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_state_shapes",
                version: 1,
            })
    }

    /// Replace collision and selection geometry of one exact staged state.
    /// Boxes are in block units; an empty slice explicitly means no shape.
    pub fn set_state_shapes(
        self,
        reg: &mut Registry<'_>,
        selector: &str,
        collision: &[CollisionBox],
        outline: &[CollisionBox],
        callback: Option<abi::ContentCollisionShape>,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_state_shapes))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field is size checked and all arrays are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_state_shapes).read())(
                reg.reg,
                s(selector),
                collision.as_ptr(),
                collision.len(),
                outline.as_ptr(),
                outline.len(),
                callback,
            )
        })
    }

    pub fn require_collision_envelope(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_collision_envelope))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_collision_envelope",
                version: 1,
            })
    }

    /// Declare the outer bounds of all boxes the state's movement callback can return.
    /// Register the callback with `set_state_shapes` first.
    pub fn set_collision_envelope(
        self,
        reg: &mut Registry<'_>,
        selector: &str,
        envelope: &CollisionBox,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_collision_envelope))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field is size checked and the envelope is borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_collision_envelope).read())(reg.reg, s(selector), envelope)
        })
    }

    /// Require itemless block registration before staging blocks.
    pub fn require_block_itemless(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_block_itemless))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_block_itemless",
                version: 1,
            })
    }

    /// Require support for block use while sneaking with occupied hands.
    pub fn require_sneak_use(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, allow_sneak_use))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.allow_sneak_use",
                version: 1,
            })
    }

    /// Suppress the generated item for a staged block. Pick-block and asItem
    /// return the existing alias item, or air when no alias is supplied.
    pub fn set_block_itemless(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        alias: Option<&str>,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_block_itemless))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is size checked and the registration and ids are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_block_itemless).read())(
                reg.reg,
                s(id),
                s(alias.unwrap_or_default()),
            )
        })
    }

    /// Opt a staged block into normal block callbacks while sneaking with either hand occupied.
    pub fn allow_sneak_use(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, allow_sneak_use))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field is size checked; registration and id are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).allow_sneak_use).read())(reg.reg, s(id))
        })
    }

    /// Require native flower-pot bindings.
    pub fn require_potted_plant(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_potted_plant))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_potted_plant",
                version: 1,
            })
    }

    /// Bind a staged single-state flower pot to a plant item.
    /// The flower pot has no generated item and its pick stack is the plant.
    pub fn set_potted_plant(
        self,
        reg: &mut Registry<'_>,
        block: &str,
        plant: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_potted_plant))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the registration and strings are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_potted_plant).read())(reg.reg, s(block), s(plant))
        })
    }

    /// Require exact map-color overrides.
    pub fn require_state_map_color(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_state_map_color))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_state_map_color",
                version: 1,
            })
    }

    /// Set the filled-map color for one exact state selector.
    pub fn set_state_map_color(
        self,
        reg: &mut Registry<'_>,
        state: &str,
        color: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_state_map_color))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the registration and strings are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_state_map_color).read())(reg.reg, s(state), s(color))
        })
    }

    /// Require resource-pack multipart models.
    pub fn require_multipart_model(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_multipart_model))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_multipart_model",
                version: 1,
            })
    }

    /// Draw the resource pack's multipart blockstate on one native display per cell.
    pub fn set_multipart_model(
        self,
        reg: &mut Registry<'_>,
        block: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_multipart_model))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the table length covers this operation and the registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_multipart_model).read())(reg.reg, s(block))
        })
    }

    /// Require native axe stripping bindings.
    pub fn require_axe_stripping(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, set_axe_stripped))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.set_axe_stripped",
                version: 1,
            })
    }

    /// Bind two staged blocks to the native axe stripping action.
    /// The native action copies shared properties into the stripped block.
    pub fn set_axe_stripped(
        self,
        reg: &mut Registry<'_>,
        source: &str,
        stripped: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_axe_stripped))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the registration and strings are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_axe_stripped).read())(reg.reg, s(source), s(stripped))
        })
    }

    /// Set a staged block's material independently of its physical state shapes.
    pub fn set_block_material(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        material: &BlockMaterial<'_>,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, set_block_material))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let definition = abi::ContentMaterialDefinition {
            template: s(material.template),
            map_color: s(material.map_color.unwrap_or_default()),
            hardness: material.hardness.unwrap_or_default(),
            override_hardness: material.hardness.is_some(),
        };
        // SAFETY: the registration, definition and borrowed strings live through the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_block_material).read())(reg.reg, s(id), &definition)
        })
    }

    pub fn require_replaced(self) -> Result<(), InterfaceUnavailable> {
        if self.0.size < abi::CONTENT_V1_BASE_SIZE + size_of::<abi::ContentReplaced>() {
            return Err(InterfaceUnavailable {
                name: "moddedmc:content.on_replaced",
                version: 1,
            });
        }
        Ok(())
    }

    pub fn require_neighbor_shape(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, on_neighbor_shape))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.on_neighbor_shape",
                version: 1,
            })
    }

    pub fn require_can_survive(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, on_can_survive))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.on_can_survive",
                version: 1,
            })
    }

    pub fn require_clone_item(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContentV1, on_clone_item))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:content.on_clone_item",
                version: 1,
            })
    }

    /// Resolve the requested stack before normal creative/survival pick handling.
    /// The callback must only read the world.
    pub fn on_clone_item(
        self,
        reg: &mut Registry<'_>,
        callback: CloneItem,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, on_clone_item))
            .ok_or(RegistrationError::InvalidDefinition)?;
        CLONE_ITEM
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the field is size checked and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_clone_item).read())(reg.reg, clone_item)
        })
    }

    /// Register a read-only predicate for this mod's blocks. False rejects placement
    /// before item consumption or breaks an existing block during a neighbor update.
    pub fn on_can_survive(
        self,
        reg: &mut Registry<'_>,
        callback: CanSurvive,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, on_can_survive))
            .ok_or(RegistrationError::InvalidDefinition)?;
        CAN_SURVIVE
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the field is size checked and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_can_survive).read())(reg.reg, can_survive)
        })
    }

    /// Register a synchronous shape update for this mod's blocks. Return air to break
    /// the block through the normal drop and replacement path. Do not write the world
    /// from this callback; return the desired state instead.
    pub fn on_neighbor_shape(
        self,
        reg: &mut Registry<'_>,
        callback: ShapeUpdate,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContentV1, on_neighbor_shape))
            .ok_or(RegistrationError::InvalidDefinition)?;
        NEIGHBOR_SHAPE
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the field is size checked and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_neighbor_shape).read())(reg.reg, neighbor_shape)
        })
    }

    /// Observe a replacement of one of this mod's blocks before its entity is removed.
    /// Copy any data needed later and defer world writes to the tick callback.
    pub fn on_replaced(
        self,
        reg: &mut Registry<'_>,
        callback: Replaced,
    ) -> Result<(), RegistrationError> {
        self.require_replaced()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        REPLACED
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the size check covers the appended function and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_replaced).read())(reg.reg, replaced)
        })
    }

    pub fn state(self, selector: &str) -> Option<u32> {
        // SAFETY: the selector is borrowed only for this call.
        let state = unsafe { ((&raw const (*self.0.ptr).state).read())(s(selector)) };
        (state != UNLOADED_STATE).then_some(state)
    }

    /// The state's full selector with every property, the reverse of [`Content::state`].
    /// `None` for an unknown state or on a server without it.
    pub fn describe_state(self, state: u32) -> Option<String> {
        if !WorldExtension::DescribeState.available(self.1) {
            return None;
        }
        let mut out = Vec::new();
        // SAFETY: the size check covers the appended field; the sink fills `out` for this call.
        let found =
            unsafe { ((&raw const (*self.1.ptr).describe_state).read())(state, sink(&mut out)) };
        found.then(|| String::from_utf8(out).ok()).flatten()
    }

    /// Vanilla `Block.asItem()` for the state's block, `minecraft:air` when it has none. `None`
    /// for an unknown state or on a server without `WorldExtension::Survival`.
    pub fn block_item(self, state: u32) -> Option<String> {
        if !WorldExtension::Survival.available(self.1) {
            return None;
        }
        let mut out = Vec::new();
        // SAFETY: the size check covers the appended field; the sink fills `out` for this call.
        let found =
            unsafe { ((&raw const (*self.1.ptr).block_item).read())(state, sink(&mut out)) };
        found.then(|| String::from_utf8(out).ok()).flatten()
    }

    pub fn command_world<'a>(self, command: &'a Command<'_>) -> Option<World<'a>> {
        // SAFETY: the command source remains live for the returned borrow.
        let raw = unsafe { ((&raw const (*self.1.ptr).command_world).read())(command.source) };
        (!raw.is_null()).then_some(World {
            raw,
            api: self.1,
            scope: PhantomData,
        })
    }
}

/// A sink that appends what the host writes to `out`.
pub(crate) fn sink(out: &mut Vec<u8>) -> abi::Sink {
    abi::Sink {
        ctx: (&raw mut *out).cast(),
        put: bytes,
    }
}

/// Collects each value the host writes as its own byte string.
unsafe extern "C" fn each(ctx: *mut c_void, _key: u64, value: abi::Str) {
    // SAFETY: ctx is the Vec the caller passed with this sink, and value is live until we return.
    unsafe { (&mut *ctx.cast::<Vec<Vec<u8>>>()).push(value.bytes().to_vec()) };
}

pub(crate) unsafe extern "C" fn bytes(ctx: *mut c_void, _key: u64, value: abi::Str) {
    // SAFETY: ctx is the Vec the caller passed with this sink, and value is live until we return.
    unsafe { (&mut *ctx.cast::<Vec<u8>>()).extend_from_slice(value.bytes()) };
}

impl World<'_> {
    /// Forward the current event batch to a compatible service synchronously.
    ///
    /// # Safety
    /// The callback must honor the borrowed content tick ABI.
    pub unsafe fn forward_events(
        self,
        tick: u64,
        events: &[ContentEvent],
        callback: abi::ContentTick,
    ) {
        // SAFETY: the world and the slice remain live until the callback returns.
        unsafe { callback(self.raw, tick, events.as_ptr(), events.len()) }
    }
    /// Dispatch a vanilla game event, optionally attributed to a loaded entity in this world.
    /// Require `effects::require()?.require_game_events()` at startup when needed.
    /// False means the host lacks support or rejected the input.
    pub fn emit_game_event(self, event_id: &str, pos: [f64; 3], source: Option<i32>) -> bool {
        crate::effects::require()
            .is_ok_and(|effects| effects.emit_game_event(self, event_id, pos, source))
    }

    pub(crate) const fn raw(&self) -> abi::WorldRef {
        self.raw
    }

    /// Opaque world handle for a synchronous cross-mod service call.
    ///
    /// The returned pointer is borrowed from the current host callback. Pass it
    /// only to a provider during this call; never retain it or use it later.
    pub fn as_raw(&self) -> abi::WorldRef {
        self.raw
    }

    /// A world handle another interface's callback passed in, using the block-world table.
    pub(crate) fn borrowed(raw: abi::WorldRef) -> Option<Self> {
        Some(World {
            raw,
            api: *WORLD_TABLE.get()?,
            scope: PhantomData,
        })
    }

    /// The canonical namespaced dimension, including custom dimensions.
    pub fn dimension_id(self) -> Option<&'static str> {
        if !WorldExtension::Dimension.available(self.api) {
            return None;
        }
        // SAFETY: the versioned entry is present, and the host returns a static name.
        let name = unsafe { ((&raw const (*self.api.ptr).dimension_id).read())(self.raw).str() };
        (!name.is_empty()).then_some(name)
    }

    /// Draw a bounded integer from the world's Java-compatible gameplay stream.
    pub fn random_int(self, bound: i32) -> Option<i32> {
        if bound <= 0 || !WorldExtension::Random.available(self.api) {
            return None;
        }
        // SAFETY: the appended entries exist and the world is borrowed.
        let value = unsafe { ((&raw const (*self.api.ptr).random_int).read())(self.raw, bound) };
        (0..bound).contains(&value).then_some(value)
    }

    /// Draw a double in [0, 1) from the same world stream.
    pub fn random_double(self) -> Option<f64> {
        if !WorldExtension::Random.available(self.api) {
            return None;
        }
        // SAFETY: the appended entries exist and the world is borrowed.
        let value = unsafe { ((&raw const (*self.api.ptr).random_double).read())(self.raw) };
        (0.0..1.0).contains(&value).then_some(value)
    }

    /// Draw a native uniform float in [0, 1) from the world gameplay stream.
    pub fn random_float(self) -> Option<f32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, random_float))?;
        // SAFETY: the field is present and the world is borrowed.
        let value = unsafe { ((&raw const (*api).random_float).read())(self.raw) };
        (0.0..1.0).contains(&value).then_some(value)
    }

    /// Draw from the native cached standard normal sampler on the same stream.
    pub fn random_gaussian(self) -> Option<f64> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, random_gaussian))?;
        // SAFETY: the field is present and the world is borrowed.
        let value = unsafe { ((&raw const (*api).random_gaussian).read())(self.raw) };
        value.is_finite().then_some(value)
    }

    /// Minimum build Y, including non-vanilla dimension configurations.
    pub fn min_y(self) -> Option<i32> {
        if !WorldExtension::DimensionMinimumY.available(self.api) {
            return None;
        }
        // SAFETY: the appended entry exists and the world is borrowed.
        let y = unsafe { ((&raw const (*self.api.ptr).min_y).read())(self.raw) };
        (y != i32::MIN).then_some(y)
    }

    /// Probe the native tool transformation without placing, damaging or consuming anything.
    pub fn can_transform_block(self, pos: Pos, face: u8, stack: &[u8]) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, can_transform_block))?;
        // SAFETY: the appended field is checked and all inputs are borrowed.
        match unsafe {
            ((&raw const (*api).can_transform_block).read())(
                self.raw,
                pos,
                face,
                abi::Str::new(stack),
            )
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn read(self, positions: &[Pos], states: &mut [u32]) -> bool {
        // SAFETY: both slices are live and disjoint; the output length is checked.
        positions.len() == states.len()
            && unsafe {
                ((&raw const (*self.api.ptr).read).read())(
                    self.raw,
                    positions.as_ptr(),
                    states.as_mut_ptr(),
                    positions.len(),
                )
            }
    }

    pub fn write(self, updates: &[BlockUpdate]) -> usize {
        // SAFETY: the slice and world handle are live.
        unsafe {
            ((&raw const (*self.api.ptr).write).read())(self.raw, updates.as_ptr(), updates.len())
        }
    }

    /// Place one saved block item at exactly `pos`, without a connected player.
    /// `face` is the clicked face (0 down, 1 up, 2 north, 3 south, 4 west, 5 east),
    /// `hit` is relative to the cell, and yaw/pitch are degrees.
    /// The source stack remains the caller's responsibility; settle its debit
    /// only on success. This operation does not make storage and placement atomic.
    pub fn place_block_item(
        self,
        pos: Pos,
        face: u8,
        hit: [f64; 3],
        yaw: f32,
        pitch: f32,
        stack: &[u8],
    ) -> bool {
        WorldExtension::PlaceBlockItem.available(self.api)
            && unsafe {
                ((&raw const (*self.api.ptr).place_block_item).read())(
                    self.raw,
                    pos,
                    face,
                    abi::Vec3(hit),
                    yaw,
                    pitch,
                    abi::Str::new(stack),
                )
            }
    }

    /// Place one item and commit exact source block-entity edits together.
    /// The caller accounts for one item inside its opaque source NBT.
    /// Unsupported native behaviours and stale participants reject without debit.
    #[allow(clippy::too_many_arguments)]
    pub fn place_block_item_journaled(
        self,
        pos: Pos,
        face: u8,
        hit: [f64; 3],
        yaw: f32,
        pitch: f32,
        stack: &[u8],
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        if !WorldExtension::JournaledBlockItemPlacement.available(self.api)
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&participants.len())
        {
            return false;
        }
        let edits: Vec<_> = participants
            .iter()
            .map(|participant| abi::ContentEntityEdit {
                position: participant.position,
                state: participant.expected.state,
                incarnation: participant.expected.incarnation,
                expected: abi::Str::new(&participant.expected.nbt),
                replacement: abi::Str::new(participant.replacement),
            })
            .collect();
        // SAFETY: the size gate includes this entry and all input slices are borrowed.
        unsafe {
            ((&raw const (*self.api.ptr).place_block_item_journaled).read())(
                self.raw,
                pos,
                face,
                abi::Vec3(hit),
                yaw,
                pitch,
                abi::Str::new(stack),
                edits.as_ptr(),
                edits.len(),
            )
        }
    }

    /// Commit one supported native placement plan with exact source edits.
    /// Never fall back to a live placement after a rejection.
    #[allow(clippy::too_many_arguments)]
    pub fn place_block_item_plan_journaled(
        self,
        pos: Pos,
        face: u8,
        hit: [f64; 3],
        yaw: f32,
        pitch: f32,
        stack: &[u8],
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        if !WorldExtension::JournaledBlockItemPlacementPlan.available(self.api)
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&participants.len())
        {
            return false;
        }
        let edits: Vec<_> = participants
            .iter()
            .map(|participant| abi::ContentEntityEdit {
                position: participant.position,
                state: participant.expected.state,
                incarnation: participant.expected.incarnation,
                expected: abi::Str::new(&participant.expected.nbt),
                replacement: abi::Str::new(participant.replacement),
            })
            .collect();
        // SAFETY: the size gate includes this entry and inputs are borrowed.
        unsafe {
            ((&raw const (*self.api.ptr).place_block_item_plan_journaled).read())(
                self.raw,
                pos,
                face,
                abi::Vec3(hit),
                yaw,
                pitch,
                abi::Str::new(stack),
                edits.as_ptr(),
                edits.len(),
            )
        }
    }

    /// Replace an exact loaded cell after non-player block placement admission.
    /// The cell must be replaceable, or of the same block type with
    /// `allow_same_block` enabled. Uses native neighbor updates.
    pub fn replace_for_entity(
        self,
        source: crate::entities::Entity<'_>,
        pos: Pos,
        expected: u32,
        next: u32,
        allow_same_block: bool,
    ) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, replace_for_entity))
        else {
            return false;
        };
        // SAFETY: the field is size-checked and both handles are borrowed for this call.
        unsafe {
            ((&raw const (*api).replace_for_entity).read())(
                self.raw,
                source.raw(),
                pos,
                expected,
                next,
                allow_same_block,
            )
        }
    }

    /// Change properties without replacing the block entity or overwriting a changed block.
    pub fn compare_state(self, pos: Pos, expected: u32, next: u32) -> bool {
        WorldExtension::CompareState.available(self.api)
            && unsafe {
                ((&raw const (*self.api.ptr).compare_state).read())(self.raw, pos, expected, next)
            }
    }

    /// Replace an exact loaded state, including across block types, with native update flags.
    /// If supplied, dispatch the game event only after a successful write.
    /// Supports UPDATE_ALL, UPDATE_MOVED and UPDATE_KNOWN_SHAPE bits, not shape resolution.
    pub fn compare_transition(
        self,
        update: BlockUpdate,
        expected: u32,
        event: Option<(&str, [f64; 3], Option<i32>)>,
    ) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, compare_transition))
        else {
            return false;
        };
        if event.is_some_and(|(id, _, _)| id.is_empty()) {
            return false;
        }
        let (id, position, source) = event.unwrap_or(("", [0.0; 3], None));
        // SAFETY: the appended entry is present; world and event string are borrowed for the call.
        unsafe {
            ((&raw const (*api).compare_transition).read())(
                self.raw,
                update,
                expected,
                s(id),
                abi::Vec3(position),
                source.unwrap_or(-1),
            )
        }
    }

    /// Invoke native fertilization, including block-specific growth and plugin events.
    /// False for an unloaded/stale state or a rejected target.
    pub fn bonemeal(self, pos: Pos, expected: u32) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, bonemeal))
        else {
            return false;
        };
        // SAFETY: field size checked; the world is borrowed for the call.
        unsafe { ((&raw const (*api).bonemeal).read())(self.raw, pos, expected) }
    }

    /// Whether a loaded block position is inside any generated structure piece.
    /// None means the host cannot answer; callers protecting blocks should fail closed.
    pub fn has_structure_piece_at(self, pos: Pos) -> Option<bool> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            has_structure_piece_at
        ))?;
        // SAFETY: the field is present and the world is borrowed for the call.
        match unsafe { ((&raw const (*api).has_structure_piece_at).read())(self.raw, pos) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Whether a loaded position is inside a piece of the named registered structure.
    pub fn has_named_structure_piece_at(self, pos: Pos, structure: &str) -> Option<bool> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            has_named_structure_piece_at
        ))?;
        // SAFETY: the field is present; the world and structure name are borrowed for the call.
        match unsafe {
            ((&raw const (*api).has_named_structure_piece_at).read())(
                self.raw,
                pos,
                abi::Str::new(structure.as_bytes()),
            )
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Read an indexed start referenced by the loaded chunk and up to `pieces.len()` pieces.
    /// Returns the total piece count, or -1 for unavailable (including older hosts),
    /// -2 for disabled generation, or -3 when no start exists at that index.
    /// Start and piece coordinates are inclusive. Pass an empty slice to query the count.
    #[must_use]
    pub fn structure_bounds_at(
        self,
        pos: Pos,
        structure: &str,
        index: usize,
        start: &mut StructureBounds,
        pieces: &mut [StructureBounds],
    ) -> i32 {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, structure_bounds_at))
        else {
            return -1;
        };
        // SAFETY: the appended field is present and all inputs and outputs are borrowed.
        unsafe {
            ((&raw const (*api).structure_bounds_at).read())(
                self.raw,
                pos,
                abi::Str::new(structure.as_bytes()),
                index,
                start,
                pieces.as_mut_ptr(),
                pieces.len(),
            )
        }
    }

    /// Apply an ordered batch, resolving neighbor shapes for entries that request it.
    pub fn write_with_neighbor_shapes(self, updates: &[BlockUpdate]) -> usize {
        if !WorldExtension::NeighborShapes.available(self.api) {
            return 0;
        }
        // SAFETY: the complete callback field and borrowed slice are live for the call.
        unsafe {
            ((&raw const (*self.api.ptr).write_with_neighbor_shapes).read())(
                self.raw,
                updates.as_ptr(),
                updates.len(),
            )
        }
    }

    pub fn entity(self, pos: Pos) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: bytes,
        };
        // SAFETY: the sink collects bytes synchronously into the live Vec.
        unsafe { ((&raw const (*self.api.ptr).read_entity).read())(self.raw, pos, sink) }
            .then_some(data)
    }

    pub fn set_entity(self, pos: Pos, nbt: &[u8]) -> bool {
        // SAFETY: World and the bytes are borrowed for this call.
        unsafe {
            ((&raw const (*self.api.ptr).write_entity).read())(self.raw, pos, abi::Str::new(nbt))
        }
    }

    /// Write custom NBT and replace a registered saved-data archive in one durable decision.
    /// Like set_entity, this replaces the custom fields without comparing an earlier cell read.
    /// Use from a serial world tick; the caller owns item accounting and must not write the
    /// archive separately. Its expected image must already be durable.
    pub fn set_entity_archive(
        self,
        pos: Pos,
        nbt: &[u8],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: the checked callback borrows the world, NBT and archive descriptor.
        WorldExtension::ContentEntityArchiveWrite.available(self.api)
            && unsafe {
                ((&raw const (*self.api.ptr).write_entity_archive).read())(
                    self.raw,
                    pos,
                    abi::Str::new(nbt),
                    &archive,
                )
            }
    }

    pub fn rotate(self, pos: Pos, axis: u8, rpm: f32) -> bool {
        // SAFETY: world is borrowed for this call.
        unsafe { ((&raw const (*self.api.ptr).rotate).read())(self.raw, pos, axis, rpm) }
    }

    /// Vanilla `Level.hasNeighborSignal`. False when unloaded or on a server without it.
    pub fn has_neighbor_signal(self, pos: Pos) -> bool {
        // SAFETY: the size check covers the appended field; world is borrowed for this call.
        WorldExtension::NeighborSignal.available(self.api)
            && unsafe { ((&raw const (*self.api.ptr).has_neighbor_signal).read())(self.raw, pos) }
    }

    /// Vanilla `Level.getBestNeighborSignal`, from 0 to 15. Gives 0 when unloaded or unavailable.
    pub fn best_neighbor_signal(self, pos: Pos) -> u8 {
        if !WorldExtension::BestNeighborSignal.available(self.api) {
            return 0;
        }
        // SAFETY: the size check covers the appended field; world is borrowed for this call.
        unsafe { ((&raw const (*self.api.ptr).best_neighbor_signal).read())(self.raw, pos) }
    }

    /// Vanilla `Level.destroyBlock(pos, drop)`. False when nothing broke or the server lacks it.
    pub fn destroy(self, pos: Pos, drop: bool) -> bool {
        // SAFETY: the size check covers the appended field; world is borrowed for this call.
        WorldExtension::Destroy.available(self.api)
            && unsafe { ((&raw const (*self.api.ptr).destroy).read())(self.raw, pos, drop) }
    }

    /// Vanilla `BlockState.isFaceSturdy`, face in down, up, north, south, west, east order.
    /// False when unloaded or on a server without it.
    pub fn face_sturdy(self, pos: Pos, face: u8) -> bool {
        // SAFETY: the size check covers the appended field; world is borrowed for this call.
        WorldExtension::FaceSturdy.available(self.api)
            && unsafe { ((&raw const (*self.api.ptr).face_sturdy).read())(self.raw, pos, face) }
    }

    /// Vanilla `BlockState.getCollisionShape(level, pos)` as boxes relative to the block's
    /// minimum corner, empty for no collision. `None` when unloaded or on a server without it.
    pub fn collision_shape(self, pos: Pos) -> Option<Vec<CollisionBox>> {
        if !WorldExtension::CollisionShape.available(self.api) {
            return None;
        }
        let mut boxes = Vec::new();
        loop {
            // SAFETY: the size check covers the appended field; `boxes` has room for its
            // capacity and the world is borrowed for this call.
            let count = unsafe {
                ((&raw const (*self.api.ptr).collision_shape).read())(
                    self.raw,
                    pos,
                    boxes.as_mut_ptr(),
                    boxes.capacity(),
                )
            };
            let count = usize::try_from(count).ok()?;
            if count <= boxes.capacity() {
                // SAFETY: the host wrote `count` boxes, within the capacity.
                unsafe { boxes.set_len(count) };
                return Some(boxes);
            }
            boxes.reserve_exact(count);
        }
    }

    /// Vanilla block support face geometry, extruded across the normal axis.
    /// Empty for an unsupported face; None when unloaded, invalid or unavailable.
    pub fn support_face_shape(self, pos: Pos, face: u8) -> Option<Vec<CollisionBox>> {
        if !WorldExtension::SupportFaces.available(self.api) {
            return None;
        }
        let mut boxes = Vec::new();
        loop {
            // SAFETY: the size check covers the extension and the host writes at most capacity.
            let count = unsafe {
                ((&raw const (*self.api.ptr).support_face_shape).read())(
                    self.raw,
                    pos,
                    face,
                    boxes.as_mut_ptr(),
                    boxes.capacity(),
                )
            };
            let count = usize::try_from(count).ok()?;
            if count <= boxes.capacity() {
                // SAFETY: the host initialized count boxes within the capacity.
                unsafe { boxes.set_len(count) };
                return Some(boxes);
            }
            boxes.reserve_exact(count);
        }
    }

    /// Vanilla SupportType.CENTER. None when unloaded, invalid or unavailable.
    pub fn center_support(self, pos: Pos, face: u8) -> Option<bool> {
        if !WorldExtension::SupportFaces.available(self.api) {
            return None;
        }
        // SAFETY: the size check covers the extension and the world is borrowed.
        match unsafe { ((&raw const (*self.api.ptr).center_support).read())(self.raw, pos, face) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Vanilla Block.canSupportCenter, including the unstable-bottom-center tag.
    pub fn can_support_center(self, pos: Pos, face: u8) -> Option<bool> {
        if !WorldExtension::SupportFaces.available(self.api) {
            return None;
        }
        // SAFETY: the size check covers the extension and the world is borrowed.
        match unsafe {
            ((&raw const (*self.api.ptr).can_support_center).read())(self.raw, pos, face)
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Fluid type registry ID, including registered fluids, `minecraft:water` for waterlogged
    /// blocks, and `minecraft:empty` for dry cells. `None` when unloaded or unavailable.
    pub fn fluid_id(self, pos: Pos) -> Option<String> {
        if !WorldExtension::FluidId.available(self.api) {
            return None;
        }
        let mut out = Vec::new();
        // SAFETY: the size check covers the appended field; the sink fills `out` for this call.
        let found = unsafe {
            ((&raw const (*self.api.ptr).fluid_id).read())(self.raw, pos, sink(&mut out))
        };
        found.then(|| String::from_utf8(out).ok()).flatten()
    }

    /// Any block entity's full saved NBT, as `restore_block_entity` takes it. `None` when there is
    /// none, the position is unloaded or the server lacks `WorldExtension::BlockEntities`.
    pub fn block_entity(self, pos: Pos) -> Option<Vec<u8>> {
        if !WorldExtension::BlockEntities.available(self.api) {
            return None;
        }
        let mut out = Vec::new();
        // SAFETY: the size check covers the appended field; the sink fills `out` for this call.
        unsafe {
            ((&raw const (*self.api.ptr).read_block_entity).read())(self.raw, pos, sink(&mut out))
        }
        .then_some(out)
    }

    /// Snapshot a loaded, occupied lectern without replacing its block entity.
    pub fn lectern_book_snapshot(self, pos: Pos) -> Option<LecternBookSnapshot> {
        if !WorldExtension::LecternBooks.available(self.api) {
            return None;
        }
        let (mut state, mut incarnation, mut page, mut stack) = (0, 0, 0, Vec::new());
        // SAFETY: the extension covers the callback and all outputs live for the call.
        unsafe {
            ((&raw const (*self.api.ptr).lectern_book_snapshot).read())(
                self.raw,
                pos,
                &mut state,
                &mut incarnation,
                &mut page,
                sink(&mut stack),
            )
        }
        .then_some(LecternBookSnapshot {
            state,
            incarnation,
            page,
            stack,
        })
    }

    /// Replace the exact live book and page; a stale snapshot leaves the lectern unchanged.
    pub fn compare_lectern_book(
        self,
        pos: Pos,
        expected: &LecternBookSnapshot,
        replacement: &[u8],
        page: i32,
    ) -> bool {
        WorldExtension::LecternBooks.available(self.api)
            && unsafe {
                // SAFETY: the extension covers the callback and all inputs are borrowed.
                ((&raw const (*self.api.ptr).compare_lectern_book).read())(
                    self.raw,
                    pos,
                    expected.state,
                    expected.incarnation,
                    expected.page,
                    abi::Str::new(&expected.stack),
                    abi::Str::new(replacement),
                    page,
                )
            }
    }

    /// Read one persistent metadata value without loading a chunk. A snapshot
    /// with no value still identifies the live entity.
    pub fn native_block_metadata(
        self,
        pos: Pos,
        namespace: &str,
        key: &str,
    ) -> Option<BlockEntityMetadataSnapshot> {
        if !WorldExtension::NativeBlockEntityMetadata.available(self.api) {
            return None;
        }
        let (mut state, mut incarnation, mut value) = (0, 0, Vec::new());
        // SAFETY: the size check covers the callback; the outputs and strings live for this call.
        unsafe {
            ((&raw const (*self.api.ptr).native_block_metadata_snapshot).read())(
                self.raw,
                pos,
                namespace.into(),
                key.into(),
                &mut state,
                &mut incarnation,
                sink(&mut value),
            )
        }
        .then_some(BlockEntityMetadataSnapshot {
            state,
            incarnation,
            value: (!value.is_empty()).then_some(value),
        })
    }

    /// Write nonempty bytes, or remove the key with `None`, against its exact snapshot.
    pub fn compare_native_block_metadata(
        self,
        pos: Pos,
        namespace: &str,
        key: &str,
        expected: &BlockEntityMetadataSnapshot,
        replacement: Option<&[u8]>,
    ) -> bool {
        if replacement.is_some_and(<[u8]>::is_empty)
            || expected.value.as_deref().is_some_and(<[u8]>::is_empty)
        {
            return false;
        }
        WorldExtension::NativeBlockEntityMetadata.available(self.api)
            && unsafe {
                // SAFETY: the size check covers the callback; all inputs are borrowed.
                ((&raw const (*self.api.ptr).compare_native_block_metadata).read())(
                    self.raw,
                    pos,
                    expected.state,
                    expected.incarnation,
                    namespace.into(),
                    key.into(),
                    abi::Str::new(expected.value.as_deref().unwrap_or_default()),
                    abi::Str::new(replacement.unwrap_or_default()),
                )
            }
    }

    /// Read an ordinary or hanging sign's row, including filtered text.
    pub fn native_sign_line(self, pos: Pos, front: bool, line: u8) -> Option<SignLineSnapshot> {
        if !WorldExtension::NativeSignLines.available(self.api) {
            return None;
        }
        let (mut state, mut incarnation, mut values) = (0, 0, Vec::<Vec<u8>>::new());
        // SAFETY: the size check covers the callback; the sink collects both borrowed strings.
        let found = unsafe {
            ((&raw const (*self.api.ptr).native_sign_line_snapshot).read())(
                self.raw,
                pos,
                front,
                line,
                &mut state,
                &mut incarnation,
                abi::Sink {
                    ctx: (&raw mut values).cast(),
                    put: each,
                },
            )
        };
        if !found {
            return None;
        }
        let [raw, filtered] = <[Vec<u8>; 2]>::try_from(values).ok()?;
        Some(SignLineSnapshot {
            state,
            incarnation,
            raw: String::from_utf8(raw).ok()?,
            filtered: String::from_utf8(filtered).ok()?,
        })
    }

    /// Replace only this row with literal text if its exact preimage still matches.
    /// The live sign, active editor, wax, color, glow and other rows are unchanged.
    pub fn compare_native_sign_line(
        self,
        pos: Pos,
        front: bool,
        line: u8,
        expected: &SignLineSnapshot,
        replacement: &str,
    ) -> bool {
        WorldExtension::NativeSignLines.available(self.api)
            && unsafe {
                // SAFETY: the size check covers the callback; all strings are borrowed.
                ((&raw const (*self.api.ptr).compare_native_sign_line).read())(
                    self.raw,
                    pos,
                    expected.state,
                    expected.incarnation,
                    front,
                    line,
                    expected.raw.as_str().into(),
                    expected.filtered.as_str().into(),
                    replacement.into(),
                )
            }
    }

    /// Queries the loaded block-entity index and native jukebox playback state.
    pub fn playing_jukebox_nearby(self, center: Pos, radius: i32) -> Option<bool> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            playing_jukebox_nearby
        ))?;
        // SAFETY: the size check covers the callback, which borrows the world for this call.
        Some(unsafe {
            ((&raw const (*api).playing_jukebox_nearby).read())(self.raw, center, radius)
        })
    }

    /// Open or close a loaded door, including its other half, sound and game event.
    pub fn set_door_open(self, pos: Pos, open: bool) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, set_door_open))
        else {
            return false;
        };
        // SAFETY: the checked callback borrows the world for this call.
        unsafe { ((&raw const (*api).set_door_open).read())(self.raw, pos, open) }
    }

    /// Replaces the block entity at `pos` with NBT from [`World::block_entity`], after the
    /// destination block is placed. False when the saved type doesn't match the destination.
    pub fn restore_block_entity(self, pos: Pos, nbt: &[u8]) -> bool {
        // SAFETY: the size check covers the appended field; the NBT is borrowed for this call.
        WorldExtension::BlockEntities.available(self.api)
            && unsafe {
                ((&raw const (*self.api.ptr).restore_block_entity).read())(
                    self.raw,
                    pos,
                    abi::Str::new(nbt),
                )
            }
    }

    /// Whether a loaded chest is obstructed. Requires `WorldExtension::ChestObstruction`.
    pub fn chest_blocked(self, pos: Pos) -> Option<bool> {
        if !WorldExtension::ChestObstruction.available(self.api) {
            return None;
        }
        // SAFETY: the checked callback borrows the world for this call.
        let blocked = unsafe { ((&raw const (*self.api.ptr).chest_blocked).read())(self.raw, pos) };
        (blocked >= 0).then_some(blocked != 0)
    }

    /// Snapshot a loaded custom block entity for a later guarded update.
    pub fn entity_snapshot(self, pos: Pos) -> Option<EntitySnapshot> {
        if !WorldExtension::ContentEntityTransaction.available(self.api) {
            return None;
        }
        let mut state = UNLOADED_STATE;
        let mut incarnation = 0;
        let mut nbt = Vec::new();
        // SAFETY: all output slots and the sink are live for this synchronous call.
        unsafe {
            ((&raw const (*self.api.ptr).content_entity_snapshot).read())(
                self.raw,
                pos,
                &mut state,
                &mut incarnation,
                sink(&mut nbt),
            )
        }
        .then_some(EntitySnapshot {
            state,
            incarnation,
            nbt,
        })
    }

    /// Write custom fields if the state, entity identity and NBT still match.
    pub fn compare_entity(self, pos: Pos, expected: &EntitySnapshot, replacement: &[u8]) -> bool {
        // SAFETY: the checked callback borrows the world and both snapshots.
        WorldExtension::ContentEntityTransaction.available(self.api)
            && unsafe {
                ((&raw const (*self.api.ptr).compare_content_entity).read())(
                    self.raw,
                    pos,
                    expected.state,
                    expected.incarnation,
                    abi::Str::new(&expected.nbt),
                    abi::Str::new(replacement),
                )
            }
    }

    /// Compare a custom entity and a registered saved-data owner in one durable decision.
    /// The caller accounts for items in both opaque images and must not write the archive again.
    /// Requires a persisted archive preimage and complete entity NBT.
    /// An identical entity replacement uses the exact live cell as a guard on the archive edit.
    pub fn compare_entity_archive(
        self,
        pos: Pos,
        expected: &EntitySnapshot,
        replacement: &[u8],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let cell = abi::ContentEntityEdit {
            position: pos,
            state: expected.state,
            incarnation: expected.incarnation,
            expected: abi::Str::new(&expected.nbt),
            replacement: abi::Str::new(replacement),
        };
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: the checked callback borrows both descriptors and their bytes.
        WorldExtension::ContentEntityArchiveTransaction.available(self.api)
            && unsafe {
                ((&raw const (*self.api.ptr).compare_content_entity_archive).read())(
                    self.raw, &cell, &archive,
                )
            }
    }

    /// Durably replace a custom cell and a registered saved-data owner together.
    /// The caller accounts for items and must not write the owner separately.
    pub fn compare_replace_entity_archive(
        self,
        pos: Pos,
        expected: &EntitySnapshot,
        destination: u32,
        replacement: Option<&[u8]>,
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        if expected.state == destination || replacement.is_some_and(<[u8]>::is_empty) {
            return false;
        }
        let cell = abi::OutputCellEdit {
            position: pos,
            state: expected.state,
            incarnation: expected.incarnation,
            expected: abi::Str::new(&expected.nbt),
            replacement_state: destination,
            replacement: abi::Str::new(replacement.unwrap_or_default()),
        };
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: the checked callback borrows both descriptors and their bytes.
        WorldExtension::ContentEntityReplacementArchiveTransaction.available(self.api)
            && unsafe {
                ((&raw const (*self.api.ptr).compare_replace_content_entity_archive).read())(
                    self.raw, &cell, &archive,
                )
            }
    }

    /// Replace a custom block and entity if the snapshot still matches. Produces no drops.
    pub fn compare_replace_entity(
        self,
        pos: Pos,
        expected: &EntitySnapshot,
        destination: u32,
        replacement: Option<&[u8]>,
    ) -> bool {
        // SAFETY: the checked callback borrows the world and both snapshots.
        WorldExtension::ContentEntityReplacement.available(self.api)
            && unsafe {
                ((&raw const (*self.api.ptr).compare_replace_content_entity).read())(
                    self.raw,
                    pos,
                    expected.state,
                    expected.incarnation,
                    abi::Str::new(&expected.nbt),
                    destination,
                    abi::Str::new(replacement.unwrap_or_default()),
                )
            }
    }

    /// The persisted overworld tick clock, shared by dimensions.
    pub fn game_time(self) -> Option<i64> {
        if !WorldExtension::GameTime.available(self.api) {
            return None;
        }
        let mut ticks = 0;
        // SAFETY: the checked callback borrows the world and a live output slot.
        unsafe { ((&raw const (*self.api.ptr).game_time).read())(self.raw, &mut ticks) }
            .then_some(ticks)
    }

    /// Use a saved tool stack on the first outline hit along a one-block ray.
    /// The ray starts at the origin block's center and ignores fluids.
    /// Requires `WorldExtension::BlockTransformer`.
    pub fn apply_block_transformer(self, origin: Pos, direction: u8, tool: &[u8]) -> bool {
        if !WorldExtension::BlockTransformer.available(self.api) {
            return false;
        }
        // SAFETY: the table includes the callback and the world and stack are borrowed.
        unsafe {
            ((&raw const (*self.api.ptr).apply_block_transformer).read())(
                self.raw,
                origin,
                direction,
                abi::Str::new(tool),
            )
        }
    }

    /// Reports the loaded state's redstone conduction, or `None` when unloaded.
    /// Requires `WorldExtension::RedstoneConductor`.
    pub fn redstone_conductor(self, pos: Pos) -> Option<bool> {
        if !WorldExtension::RedstoneConductor.available(self.api) {
            return None;
        }
        // SAFETY: the table includes the callback and the world is borrowed.
        let value =
            unsafe { ((&raw const (*self.api.ptr).redstone_conductor).read())(self.raw, pos) };
        (value >= 0).then_some(value != 0)
    }

    /// Vanilla `Block.getDrops` with `tool` (`None` for an empty hand), as saved stacks, without
    /// breaking the block or spawning them. `None` when unloaded or on a server without it.
    pub fn block_drops(self, pos: Pos, tool: Option<&[u8]>) -> Option<Vec<Vec<u8>>> {
        if !WorldExtension::BlockDrops.available(self.api) {
            return None;
        }
        // SAFETY: the size check covers the appended field.
        self.collect_block_drops(pos, tool, unsafe {
            (&raw const (*self.api.ptr).block_drops).read()
        })
    }

    /// Roll loot with an unspawned player-typed actor at the block.
    /// Requires `WorldExtension::PlayerActorBlockDrops`.
    pub fn block_drops_with_player_actor(self, pos: Pos, tool: &[u8]) -> Option<Vec<Vec<u8>>> {
        if !WorldExtension::PlayerActorBlockDrops.available(self.api) {
            return None;
        }
        // SAFETY: the size check covers the appended field.
        let callback = unsafe { (&raw const (*self.api.ptr).block_drops_with_player_actor).read() };
        self.collect_block_drops(pos, Some(tool), callback)
    }

    fn collect_block_drops(
        self,
        pos: Pos,
        tool: Option<&[u8]>,
        callback: unsafe extern "C" fn(abi::WorldRef, Pos, abi::Str, abi::Sink) -> bool,
    ) -> Option<Vec<Vec<u8>>> {
        let mut stacks: Vec<Vec<u8>> = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut stacks).cast(),
            put: each,
        };
        let tool = abi::Str::new(tool.unwrap_or_default());
        // SAFETY: the callback borrows the world and tool, and the sink fills stacks during the call.
        unsafe { callback(self.raw, pos, tool, sink) }.then_some(stacks)
    }

    /// The overworld clock's ticks and whether this dimension has a fixed time. See
    /// [`abi::DayTime`]. `None` on a server without `WorldExtension::Survival`.
    pub fn day_time(self) -> Option<abi::DayTime> {
        if !WorldExtension::Survival.available(self.api) {
            return None;
        }
        let mut out = abi::DayTime::default();
        // SAFETY: the size check covers the appended field; `out` is live for the call.
        unsafe { ((&raw const (*self.api.ptr).day_time).read())(self.raw, &raw mut out) }
            .then_some(out)
    }

    /// Vanilla `getDestroySpeed`: the block's hardness, negative when unbreakable. `None` when
    /// unloaded.
    pub fn destroy_speed(self, pos: Pos) -> Option<f32> {
        if !WorldExtension::Survival.available(self.api) {
            return None;
        }
        let mut out = 0.0;
        // SAFETY: the size check covers the appended field; `out` is live for the call.
        unsafe { ((&raw const (*self.api.ptr).destroy_speed).read())(self.raw, pos, &raw mut out) }
            .then_some(out)
    }

    /// Apply the copper cleaning and switch activation effects of lightning to loaded blocks.
    pub fn lightning_interact(self, positions: &[Pos]) -> Option<usize> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, lightning_interact))?;
        // SAFETY: the appended field is size checked and the slice is borrowed for the call.
        Some(unsafe {
            ((&raw const (*api).lightning_interact).read())(
                self.raw,
                positions.as_ptr(),
                positions.len(),
            )
        })
    }

    /// Vanilla BlockState.isSolid for the current loaded block.
    pub fn block_solid(self, pos: Pos) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, block_solid))?;
        // SAFETY: the appended field is size checked and the world is borrowed.
        match unsafe { ((&raw const (*api).block_solid).read())(self.raw, pos) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Current world difficulty, or None on an older host.
    pub fn difficulty(self) -> Option<Difficulty> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, difficulty))?;
        // SAFETY: the appended field is size checked and the world is borrowed.
        match unsafe { ((&raw const (*api).difficulty).read())(self.raw) } {
            0 => Some(Difficulty::Peaceful),
            1 => Some(Difficulty::Easy),
            2 => Some(Difficulty::Normal),
            3 => Some(Difficulty::Hard),
            _ => None,
        }
    }

    /// Sea level configured by this world's generator, or None if unavailable.
    pub fn sea_level(self) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, sea_level))?;
        // SAFETY: the appended field is size checked and the world is borrowed.
        let y = unsafe { ((&raw const (*api).sea_level).read())(self.raw) };
        (y != i32::MIN).then_some(y)
    }

    /// Vanilla BlockState.canOcclude for a loaded position.
    pub fn block_can_occlude(self, pos: Pos) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, block_can_occlude))?;
        // SAFETY: the appended field is size checked and the world is borrowed.
        match unsafe { ((&raw const (*api).block_can_occlude).read())(self.raw, pos) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Vanilla `BlockState.isSolidRender`, or `None` for an unavailable position or older host.
    pub fn block_solid_render(self, pos: Pos) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, block_solid_render))?;
        // SAFETY: the appended field is size checked and the world is borrowed.
        match unsafe { ((&raw const (*api).block_solid_render).read())(self.raw, pos) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Break the exact state after entity-change and protected-block vetoes.
    /// None when unavailable; Some(false) when vetoed or the state changed.
    pub fn break_block_as_entity(
        self,
        source: crate::entities::Entity<'_>,
        pos: Pos,
        expected: u32,
        drop: bool,
    ) -> Option<bool> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            break_block_as_entity
        ))?;
        // SAFETY: the appended field is size checked and both handles are borrowed.
        match unsafe {
            ((&raw const (*api).break_block_as_entity).read())(
                self.raw,
                source.raw(),
                pos,
                expected,
                drop,
            )
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Piston reaction, replaceability and block-entity presence for the loaded block.
    pub fn block_movement_properties(self, pos: Pos) -> Option<abi::BlockMovementProperties> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            block_movement_properties
        ))?;
        let mut properties = abi::BlockMovementProperties::default();
        // SAFETY: the appended field is size checked and the result is borrowed for the call.
        unsafe {
            ((&raw const (*api).block_movement_properties).read())(
                self.raw,
                pos,
                &raw mut properties,
            )
        }
        .then_some(properties)
    }

    /// Vanilla `canSurvive` for `state` placed at `pos`, without placing it. `None` for an unknown
    /// state or an unloaded position.
    pub fn can_survive(self, pos: Pos, state: u32) -> Option<bool> {
        if !WorldExtension::Survival.available(self.api) {
            return None;
        }
        // SAFETY: the size check covers the appended field.
        match unsafe { ((&raw const (*self.api.ptr).can_survive).read())(self.raw, pos, state) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Native hostile-spawn light and difficulty check, without a floor predicate.
    pub fn monster_spawn_dark(self, pos: Pos) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, monster_spawn_dark))?;
        // SAFETY: the field is size checked and the world is borrowed.
        Some(unsafe { ((&raw const (*api).monster_spawn_dark).read())(self.raw, pos) })
    }

    /// Returns vanilla raw brightness at a loaded position.
    pub fn raw_brightness(self, pos: Pos, sky_darken: u8) -> Option<u8> {
        if !WorldExtension::RawBrightness.available(self.api) {
            return None;
        }
        // SAFETY: the size check covers the appended field and the world is borrowed.
        let light = unsafe {
            ((&raw const (*self.api.ptr).raw_brightness).read())(self.raw, pos, sky_darken)
        };
        u8::try_from(light).ok()
    }

    /// Raw sky light, independent of block light, time and weather.
    pub fn sky_light(self, pos: Pos) -> Option<u8> {
        if !WorldExtension::SkyLight.available(self.api) {
            return None;
        }
        // SAFETY: both appended fields are size checked and the world is borrowed.
        let light = unsafe { ((&raw const (*self.api.ptr).sky_light).read())(self.raw, pos) };
        u8::try_from(light).ok().filter(|&value| value <= 15)
    }

    /// Current sky darkening from the world's time and weather.
    pub fn sky_darken(self) -> Option<u8> {
        if !WorldExtension::SkyLight.available(self.api) {
            return None;
        }
        // SAFETY: both appended fields are size checked and the world is borrowed.
        let dark = unsafe { ((&raw const (*self.api.ptr).sky_darken).read())(self.raw) };
        u8::try_from(dark).ok().filter(|&value| value <= 15)
    }

    /// Vanilla Block.getExplosionResistance, including a custom block's
    /// registered physics override but not the fluid's resistance.
    /// None on an older host or at an unloaded/out-of-height position.
    pub fn blast_resistance(self, pos: Pos) -> Option<f32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, blast_resistance))?;
        let mut out = 0.0;
        // SAFETY: the appended field is size checked and the world and output are borrowed.
        unsafe { ((&raw const (*api).blast_resistance).read())(self.raw, pos, &mut out) }
            .then_some(out)
    }

    /// Dispatch a source-less TNT explosion, respecting the world's TNT
    /// drop-decay gamerule and normal explosion events, with optional fire.
    /// None on older hosts; Some(false) for invalid input (power must be
    /// finite, positive and at most 64, with a loaded center).
    /// Some(true) indicates dispatch, not that plugins allowed the explosion.
    pub fn tnt_explosion(self, center: [f64; 3], power: f32, fire: bool) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, tnt_explosion))?;
        // SAFETY: the appended function is size checked and the world is borrowed.
        Some(unsafe {
            ((&raw const (*api).tnt_explosion).read())(self.raw, abi::Vec3(center), power, fire)
        })
    }

    /// Dispatch a source-attributed explosion with native blast resistance,
    /// damage, knockback, mob griefing and mob explosion drop-decay rules.
    /// The source must be in this loaded world; finite power in (0, 64].
    pub fn mob_explosion_from(
        self,
        source: crate::entities::Entity<'_>,
        center: [f64; 3],
        power: f32,
        fire: bool,
    ) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, mob_explosion_from))?;
        // SAFETY: field size checked; world and source are borrowed.
        Some(unsafe {
            ((&raw const (*api).mob_explosion_from).read())(
                self.raw,
                source.raw(),
                abi::Vec3(center),
                power,
                fire,
            )
        })
    }

    /// Convert an exact unsupported block to a native falling entity, retaining
    /// its state through landing and saving. None if unavailable, cancelled,
    /// supported, unloaded, stale, air, liquid, a vanilla block entity, or a
    /// custom block with nonempty saved data.
    pub fn fall_block(self, pos: Pos, expected: u32) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, fall_block))?;
        // SAFETY: the appended field is size checked; world is borrowed.
        let id = unsafe { ((&raw const (*api).fall_block).read())(self.raw, pos, expected) };
        (id >= 0).then_some(id)
    }

    /// As `fall_block`, but the entity falls toward the ceiling.
    pub fn fall_block_upward(self, pos: Pos, expected: u32) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, fall_block_upward))?;
        // SAFETY: the appended field is present and world is borrowed for the call.
        let id = unsafe { ((&raw const (*api).fall_block_upward).read())(self.raw, pos, expected) };
        (id >= 0).then_some(id)
    }

    pub fn is_thundering(self) -> bool {
        // SAFETY: the optional field is size-checked and the world is borrowed.
        WorldExtension::Weather.available(self.api)
            && unsafe { ((&raw const (*self.api.ptr).is_thundering).read())(self.raw) }
    }

    /// Weather mode: 0 clear, 1 rain, 2 thunder. None means the host lacks the call.
    pub fn set_weather(self, mode: u8, ticks: i32) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, set_weather))?;
        // SAFETY: the field is size checked and the world is borrowed.
        Some(unsafe { ((&raw const (*api).set_weather).read())(self.raw, mode, ticks) })
    }

    /// Raw weather flags and independent timers, including the weather-cycle gamerule.
    pub fn weather_state(self) -> Option<WeatherState> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, weather_state))?;
        let mut out = WeatherState::default();
        // SAFETY: the field is size checked and the output and world live for this call.
        unsafe { ((&raw const (*api).weather_state).read())(self.raw, &raw mut out) }.then_some(out)
    }

    /// Vanilla `Level.getSignal(pos, direction)`, from 0 to 15, direction in down, up, north,
    /// south, west, east order. Gives 0 when unloaded or unavailable.
    pub fn signal(self, pos: Pos, direction: u8) -> u8 {
        if !WorldExtension::Signal.available(self.api) {
            return 0;
        }
        // SAFETY: the size check covers the appended field; world is borrowed for this call.
        unsafe { ((&raw const (*self.api.ptr).signal).read())(self.raw, pos, direction) }
    }

    /// Vanilla `Level.updateNeighborsAt(pos, block)` with the block now at `pos`. False when
    /// unloaded or unavailable.
    pub fn update_neighbors(self, pos: Pos) -> bool {
        // SAFETY: the size check covers the appended field; world is borrowed for this call.
        WorldExtension::Signal.available(self.api)
            && unsafe { ((&raw const (*self.api.ptr).update_neighbors).read())(self.raw, pos) }
    }

    /// Vanilla `Level.updateNeighbourForOutputSignal`. Call after changing the
    /// data used by a comparator, for each affected block position.
    pub fn update_comparator_output(self, pos: Pos) -> bool {
        // SAFETY: the size check covers the appended field; world is borrowed.
        WorldExtension::ComparatorOutputUpdate.available(self.api)
            && unsafe {
                ((&raw const (*self.api.ptr).update_comparator_output).read())(self.raw, pos)
            }
    }

    /// Replace weather flags and timers without changing the gamerule.
    pub fn set_weather_state(self, state: WeatherState) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, set_weather_state))?;
        // SAFETY: the field is size checked and the world is borrowed.
        Some(unsafe { ((&raw const (*api).set_weather_state).read())(self.raw, state) })
    }

    /// First collider block and nearest entity before it, excluding an optional entity id.
    /// None means invalid inputs or an older host; a successful miss contains two Nones.
    pub fn raycast(
        self,
        from: [f64; 3],
        to: [f64; 3],
        except: Option<i32>,
    ) -> Option<(Option<Pos>, Option<i32>)> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, raycast))?;
        let mut block = Pos { x: 0, y: 0, z: 0 };
        let mut entity = -1;
        // SAFETY: the field is size checked and both outputs live for this call.
        let hit = unsafe {
            ((&raw const (*api).raycast).read())(
                self.raw,
                abi::Vec3(from),
                abi::Vec3(to),
                except.unwrap_or(-1),
                &raw mut block,
                &raw mut entity,
            )
        };
        (hit >= 0).then_some(((hit == 1).then_some(block), (entity >= 0).then_some(entity)))
    }

    /// First tagged block outline hit (no fluids or entities), or the miss endpoint.
    /// None means an older host, invalid input, unknown tag or unloaded traversal cell.
    pub fn filtered_outline(
        self,
        from: [f64; 3],
        to: [f64; 3],
        tag: &str,
    ) -> Option<abi::OutlineHit> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, filtered_outline))?;
        let mut out = abi::OutlineHit::default();
        // SAFETY: size-checked field, borrowed world/tag and writable output.
        unsafe {
            ((&raw const (*api).filtered_outline).read())(
                self.raw,
                abi::Vec3(from),
                abi::Vec3(to),
                s(tag),
                &raw mut out,
            )
        }
        .then_some(out)
    }

    /// First block outline hit (no fluids or entities), or the miss endpoint.
    /// Uses the empty collision context; None means unavailable or invalid input.
    pub fn outline(self, from: [f64; 3], to: [f64; 3]) -> Option<abi::OutlineHit> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, outline))?;
        let mut out = abi::OutlineHit::default();
        // SAFETY: size-checked field, borrowed world and writable output.
        unsafe {
            ((&raw const (*api).outline).read())(
                self.raw,
                abi::Vec3(from),
                abi::Vec3(to),
                &raw mut out,
            )
        }
        .then_some(out)
    }

    /// First block outline or nonempty fluid shape hit, or the miss endpoint.
    /// None means invalid input or an unloaded cell along the trace.
    pub fn outline_with_fluids(self, from: [f64; 3], to: [f64; 3]) -> Option<abi::OutlineHit> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, outline_with_fluids))?;
        let mut out = abi::OutlineHit::default();
        // SAFETY: size-checked field, borrowed world and writable output.
        unsafe {
            ((&raw const (*api).outline_with_fluids).read())(
                self.raw,
                abi::Vec3(from),
                abi::Vec3(to),
                &raw mut out,
            )
        }
        .then_some(out)
    }

    /// Highest safe standing Y in this column. May fetch one missing chunk;
    /// None means unavailable (including an older host) or no safe standing position.
    pub fn safe_landing_y(self, x: i32, z: i32) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, safe_landing_y))?;
        // SAFETY: the field is size-checked and the world is borrowed.
        let y = unsafe { ((&raw const (*api).safe_landing_y).read())(self.raw, x, z) };
        (y != i32::MIN).then_some(y)
    }

    /// Highest safe standing Y in an already loaded column of this world.
    /// Never fetches or generates chunks; None means unsafe or unavailable.
    pub fn safe_landing_y_loaded(self, x: i32, z: i32) -> Option<i32> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            safe_landing_y_loaded
        ))?;
        // SAFETY: the field is size-checked and the world is borrowed.
        let y = unsafe { ((&raw const (*api).safe_landing_y_loaded).read())(self.raw, x, z) };
        (y != i32::MIN).then_some(y)
    }

    /// Harvest and replant an exact loaded crop using a player's live hand and permissions.
    /// False if the crop, player or permissions changed or the host lacks the capability.
    pub fn harvest_replant(
        self,
        player: crate::entities::Entity<'_>,
        pos: Pos,
        mature: u32,
        replanted: u32,
        main_hand: bool,
    ) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, harvest_replant))
        else {
            return false;
        };
        // SAFETY: the appended callback is size-checked and both handles are borrowed.
        unsafe {
            ((&raw const (*api).harvest_replant).read())(
                self.raw,
                player.raw(),
                pos,
                mature,
                replanted,
                main_hand,
            )
        }
    }

    /// Find the nearest safe standing Y to a height hint without loading chunks.
    pub fn safe_landing_near_loaded(self, x: i32, z: i32, y_hint: i32) -> SafeLanding {
        let Some(api) = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            safe_landing_near_loaded
        )) else {
            return SafeLanding::Unavailable;
        };
        // SAFETY: the optional field is size-checked and the world is borrowed.
        match unsafe {
            ((&raw const (*api).safe_landing_near_loaded).read())(self.raw, x, z, y_hint)
        } {
            i32::MIN => SafeLanding::Unavailable,
            i32::MAX => SafeLanding::Unsafe,
            y => SafeLanding::StandingAt(y),
        }
    }

    /// Whether the biome at `pos` is `biomes`, a biome id or a `#tag`; `None` when unloaded.
    pub fn in_biome(self, pos: Pos, biomes: &str) -> Option<bool> {
        if !WorldExtension::Surface.available(self.api) {
            return None;
        }
        // SAFETY: the optional field is size-checked and the world is borrowed.
        let found = unsafe {
            ((&raw const (*self.api.ptr).in_biome).read())(self.raw, pos, crate::s(biomes))
        };
        match found {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Replace the containing loaded section's 4×4×4 quart-biome palette.
    /// IDs are ordered x, then z, then y (x varies fastest).
    pub fn set_biome_section(self, pos: Pos, ids: &[&str; 64]) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, set_biome_section))
        else {
            return false;
        };
        let ids = ids.map(abi::Str::from);
        // SAFETY: all arguments are borrowed for this synchronous call.
        unsafe {
            ((&raw const (*api).set_biome_section).read())(self.raw, pos, ids.as_ptr(), ids.len())
        }
    }

    /// Loaded biome water color as packed 0xRRGGBB, or None if unavailable.
    pub fn biome_water_color(self, pos: Pos) -> Option<u32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, biome_water_color))?;
        // SAFETY: the field is size-checked and the world is borrowed for the call.
        let rgb = unsafe { ((&raw const (*api).biome_water_color).read())(self.raw, pos) };
        u32::try_from(rgb).ok().filter(|rgb| *rgb <= 0xff_ffff)
    }

    /// Sample loaded columns in input order without loading or generating chunks.
    /// Each color is packed 0xRRGGBB. Unavailable and transparent columns are -1.
    pub fn surface_map_colors(self, columns: &[[i32; 2]]) -> Option<Vec<i32>> {
        if columns.len() > abi::MAX_SURFACE_MAP_COLORS {
            return None;
        }
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, surface_map_colors))?;
        let mut colors = vec![-1; columns.len()];
        // SAFETY: the field is size-checked and both buffers cover the given count.
        unsafe {
            ((&raw const (*api).surface_map_colors).read())(
                self.raw,
                columns.as_ptr(),
                colors.as_mut_ptr(),
                columns.len(),
            )
        }
        .then_some(colors)
    }

    /// Vanilla `Level.getHeight` for an [`abi::heightmap`] type; `None` when unloaded.
    pub fn surface_height(self, x: i32, z: i32, heightmap: u8) -> Option<i32> {
        if !WorldExtension::Surface.available(self.api) {
            return None;
        }
        // SAFETY: the optional field is size-checked and the world is borrowed.
        let y = unsafe {
            ((&raw const (*self.api.ptr).surface_height).read())(self.raw, x, z, heightmap)
        };
        (y != i32::MIN).then_some(y)
    }

    /// Vanilla `Level.canSeeSky`.
    pub fn can_see_sky(self, pos: Pos) -> bool {
        // SAFETY: the optional field is size-checked and the world is borrowed.
        WorldExtension::Surface.available(self.api)
            && unsafe { ((&raw const (*self.api.ptr).can_see_sky).read())(self.raw, pos) }
    }

    /// First collision-shape hit, ignoring fluids and entities, or the miss endpoint and face.
    /// The trace never loads chunks and uses air for unloaded blocks.
    pub fn clip_colliders(self, from: [f64; 3], to: [f64; 3]) -> Option<abi::OutlineHit> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, clip_colliders))?;
        let mut out = abi::OutlineHit::default();
        // SAFETY: size-checked field, borrowed world and writable output.
        unsafe {
            ((&raw const (*api).clip_colliders).read())(
                self.raw,
                abi::Vec3(from),
                abi::Vec3(to),
                &raw mut out,
            )
        }
        .then_some(out)
    }

    /// First Y above the last matching block predicted by the noise generator.
    /// Sampling uses the ungenerated column and never opens or generates a chunk.
    pub fn noise_column_top(self, x: i32, z: i32, block: &str) -> Option<i32> {
        let table = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, noise_column_top))?;
        let mut y = 0;
        // SAFETY: the table entry is present and the world, block key and output are live.
        unsafe {
            ((&raw const (*table).noise_column_top).read())(self.raw, x, z, s(block), &raw mut y)
        }
        .then_some(y)
    }

    /// Read the generation seed without consulting world data or loading chunks.
    pub fn generation_seed(self) -> Option<u64> {
        let table = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, generation_seed))?;
        let mut seed = 0;
        // SAFETY: the table entry is present and the world and output are live.
        unsafe { ((&raw const (*table).generation_seed).read())(self.raw, &raw mut seed) }
            .then_some(seed)
    }

    /// Harvest the honey of an exact native hive state, releasing the saved occupants.
    /// The caller owns the resulting item drops. Radius and durations control nearby bees.
    pub fn harvest_beehive(
        self,
        pos: Pos,
        expected: u32,
        raider: crate::entities::Entity<'_>,
        radius: f64,
        anger_ticks: i32,
        stay_out_ticks: i32,
    ) -> Option<u8> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, harvest_beehive))?;
        // SAFETY: the field is present and both handles are borrowed for the call.
        let result = unsafe {
            ((&raw const (*api).harvest_beehive).read())(
                self.raw,
                pos,
                expected,
                raider.raw(),
                radius,
                anger_ticks,
                stay_out_ticks,
            )
        };
        u8::try_from(result).ok()
    }

    /// Native rain exposure, including sky, shelter and biome precipitation.
    /// Returns None when the host field or the cell is unavailable.
    pub fn raining_at(self, pos: Pos) -> Option<bool> {
        let table = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, raining_at))?;
        // SAFETY: the field is size-checked and the world is borrowed for the call.
        match unsafe { ((&raw const (*table).raining_at).read())(self.raw, pos) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Native snow exposure, including sky, shelter and temperature at the cell.
    pub fn snowing_at(self, pos: Pos) -> Option<bool> {
        let table = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, snowing_at))?;
        // SAFETY: the field is size-checked and the world is borrowed.
        match unsafe { ((&raw const (*table).snowing_at).read())(self.raw, pos) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Ring a loaded native bell if its state still matches. Direction is a horizontal face (2–5).
    pub fn ring_bell(self, pos: Pos, expected: u32, direction: u8) -> bool {
        let Some(table) = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, ring_bell))
        else {
            return false;
        };
        // SAFETY: the field is size-checked and the world is borrowed for the call.
        unsafe { ((&raw const (*table).ring_bell).read())(self.raw, pos, expected, direction) }
    }

    /// Batch version of [`has_neighbor_signal`](Self::has_neighbor_signal). Writes 1 for powered
    /// loaded positions and 0 otherwise, falling back to single-position calls on older hosts.
    pub fn has_neighbor_signal_batch(self, positions: &[Pos], out: &mut [u8]) -> bool {
        if positions.len() != out.len() {
            return false;
        }
        if positions.is_empty() {
            return true;
        }
        if let Some(table) = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            has_neighbor_signal_batch
        )) {
            let mut offset = 0;
            while offset < positions.len() {
                let len = (positions.len() - offset).min(abi::MAX_BATCH);
                // SAFETY: the field is size-checked and both slices cover `len` elements.
                let ok = unsafe {
                    ((&raw const (*table).has_neighbor_signal_batch).read())(
                        self.raw,
                        positions.as_ptr().add(offset),
                        out.as_mut_ptr().add(offset),
                        len,
                    )
                };
                if !ok {
                    return false;
                }
                offset += len;
            }
            return true;
        }
        for (&pos, slot) in positions.iter().zip(out.iter_mut()) {
            *slot = u8::from(self.has_neighbor_signal(pos));
        }
        true
    }

    /// Batch version of [`rotate`](Self::rotate). Applies all entries under one host lock,
    /// falling back to per-entry calls on older hosts. Returns the number accepted.
    pub fn rotate_batch(self, entries: &[BlockRotation]) -> usize {
        if entries.is_empty() {
            return 0;
        }
        if let Some(table) = self
            .api
            .upto(std::mem::offset_of!(abi::BlockWorldV1, rotate_batch))
        {
            let mut accepted = 0;
            for chunk in entries.chunks(abi::MAX_BATCH) {
                // SAFETY: the field is size-checked and `chunk` is borrowed for the call.
                accepted += unsafe {
                    ((&raw const (*table).rotate_batch).read())(
                        self.raw,
                        chunk.as_ptr(),
                        chunk.len(),
                    )
                };
            }
            return accepted;
        }
        entries
            .iter()
            .filter(|entry| self.rotate(entry.pos, entry.axis, entry.rpm))
            .count()
    }

    /// Batch version of [`set_entity`](Self::set_entity). Writes each `(pos, nbt)` entry and
    /// sets `applied[i]` to 1 on success and 0 on failure, falling back on older hosts.
    pub fn set_entities_batch(self, entries: &[(Pos, &[u8])], applied: &mut [u8]) -> usize {
        if entries.len() != applied.len() || entries.is_empty() {
            return 0;
        }
        if let Some(table) = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            write_entities_batch
        )) {
            let mut raw = Vec::with_capacity(entries.len().min(abi::MAX_BATCH));
            let mut total = 0;
            let mut offset = 0;
            while offset < entries.len() {
                let len = (entries.len() - offset).min(abi::MAX_BATCH);
                raw.clear();
                raw.extend(entries[offset..offset + len].iter().map(|&(pos, nbt)| {
                    abi::BlockEntityWrite {
                        pos,
                        nbt: abi::Str::new(nbt),
                    }
                }));
                // SAFETY: the field is size-checked and `raw` + `applied` cover `len` entries.
                total += unsafe {
                    ((&raw const (*table).write_entities_batch).read())(
                        self.raw,
                        raw.as_ptr(),
                        applied.as_mut_ptr().add(offset),
                        len,
                    )
                };
                offset += len;
            }
            return total;
        }
        let mut total = 0;
        for (&(pos, nbt), slot) in entries.iter().zip(applied.iter_mut()) {
            let ok = self.set_entity(pos, nbt);
            *slot = u8::from(ok);
            total += usize::from(ok);
        }
        total
    }

    /// Read each loaded custom block entity's monotonic write version (0 when absent or
    /// unloaded). Returns false on older hosts without this batch operation.
    pub fn content_entity_versions_batch(self, positions: &[Pos], out: &mut [u64]) -> bool {
        if positions.len() != out.len() {
            return false;
        }
        let Some(table) = self.api.upto(std::mem::offset_of!(
            abi::BlockWorldV1,
            content_entity_versions_batch
        )) else {
            return false;
        };
        let mut offset = 0;
        while offset < positions.len() {
            let len = (positions.len() - offset).min(abi::MAX_BATCH);
            // SAFETY: the field is size-checked and both slices cover `len` entries.
            let ok = unsafe {
                ((&raw const (*table).content_entity_versions_batch).read())(
                    self.raw,
                    positions.as_ptr().add(offset),
                    out.as_mut_ptr().add(offset),
                    len,
                )
            };
            if !ok {
                return false;
            }
            offset += len;
        }
        true
    }

    pub fn id(self) -> usize {
        self.raw as usize
    }
}
