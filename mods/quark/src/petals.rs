//! Quark 4.1-490 PetalsOnWaterModule and WaterPetalBlock.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, CollisionBox},
    block_output::CellEdit,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Block, BlockMaterial, Content, State, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension},
    fluid_world,
    interaction::PreUseRay,
    mobs::{self, MobsExtension},
    multi_entity_cas, native_item_use,
    player_transactions::SlotEdit,
};

use crate::{CONTENT, IDENTITY};

const ID: &str = "quark:water_pink_petals";
pub(crate) const ITEM: &str = "minecraft:pink_petals";
const DIRECTIONS: [&str; 4] = ["north", "east", "south", "west"];
static ENABLED: OnceLock<bool> = OnceLock::new();
static STATES: OnceLock<[u32; 16]> = OnceLock::new();

fn properties(index: usize) -> String {
    format!(
        "facing={},flower_amount={}",
        DIRECTIONS[index / 4],
        index % 4 + 1
    )
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if !*ENABLED.get_or_init(|| crate::module_enabled("petals-on-water.json")) {
        return Ok(());
    }
    content.require_extension(WorldExtension::DescribeState)?;
    content.require_block_itemless()?;
    content.require_block_entityless()?;
    content.require_extension(WorldExtension::CompareState)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    entities::require()?.require_extension(EntitiesExtension::MayBuild)?;
    entities::require()?.require_extension(EntitiesExtension::MobGeometry)?;
    entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
    native_item_use::require()?;
    fluid_world::require_contact()?;
    multi_entity_cas::require_player_cells()?;
    Ok(())
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if ENABLED.get() != Some(&true) {
        return Ok(());
    }
    let names = std::array::from_fn::<_, 16, _>(properties);
    let models =
        std::array::from_fn::<_, 4, _>(|i| format!("quark:block/water_pink_petals_{}", i + 1));
    let states = std::array::from_fn::<_, 16, _>(|i| State {
        properties: &names[i],
        physical: "minecraft:short_grass",
        model: &models[i % 4],
        rotating_model: "",
        x: 0,
        y: [0, 90, 180, 270][i / 4],
        orientation: IDENTITY,
        shape: &[],
    });
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Pink Petals",
            entity: "",
            item_model: "",
            states: &states,
        },
        None,
    )?;
    content.set_block_itemless(reg, ID, Some(ITEM))?;
    content.set_block_entityless(reg, ID)?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: ITEM,
            hardness: None,
            map_color: None,
        },
    )?;
    physics.set(reg, ID, 0.1, 0.1, false, ITEM)?;
    for name in names {
        let selector = format!("{ID}[{name}]");
        content.set_state_shapes(
            reg,
            &selector,
            &[],
            &[CollisionBox {
                min: [0.0; 3],
                max: [1.0, 3.0 / 16.0, 1.0],
            }],
            None,
        )?;
        physics.set_state_predicates(
            reg,
            &selector,
            StatePredicates {
                piston: Some(PistonReaction::Destroy),
                ..StatePredicates::default()
            },
        )?;
    }
    Ok(())
}

fn states() -> Option<&'static [u32; 16]> {
    if ENABLED.get() != Some(&true) {
        return None;
    }
    if let Some(states) = STATES.get() {
        return Some(states);
    }
    let content = CONTENT.get()?;
    let mut ids = [0; 16];
    for (i, id) in ids.iter_mut().enumerate() {
        *id = content.state(&format!("{ID}[{}]", properties(i)))?;
    }
    Some(STATES.get_or_init(|| ids))
}

fn source(world: World<'_>, pos: Pos) -> bool {
    world.block_state(pos).is_some_and(|s| {
        CONTENT
            .get()
            .and_then(|api| api.state("minecraft:water[level=0]"))
            == Some(s)
    })
}

pub(crate) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> bool {
    states().is_none_or(|ids| !ids.contains(&state))
        || source(
            world,
            Pos {
                y: pos.y - 1,
                ..pos
            },
        )
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5)
}

pub(crate) fn active() -> bool {
    ENABLED.get() == Some(&true)
}

// The block packet describes the solid hit behind a water surface. Only
// ordinary item use should trace through to the source in that case.
pub(crate) fn click(ray: &PreUseRay<'_>) -> bool {
    let Some((mut pos, face)) = ray.block else {
        return false;
    };
    if !active() || !ray.may_build || crate::item_id(ray.stack_nbt).as_deref() != Some(ITEM) {
        return false;
    }
    if face == 1
        && !source(ray.world, pos)
        && !ray
            .world
            .block_state(pos)
            .is_some_and(|state| states().is_some_and(|ids| ids.contains(&state)))
    {
        pos.y += 1;
    }
    place(ray.world, ray.player, ray.main_hand, ray.stack_nbt, pos).is_some()
}

pub(crate) fn use_on_air(action: &native_item_use::Use<'_>) -> Option<()> {
    let player = action.player;
    if !player.may_build() {
        return None;
    }
    let mut eye = player.view()?.position;
    eye[1] += player.eye_height()?;
    let reach = player.attribute_value("minecraft:block_interaction_range")?;
    let yaw = f64::from(action.yaw).to_radians();
    let pitch = f64::from(action.pitch).to_radians();
    let direction = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let end = std::array::from_fn(|i| eye[i] + direction[i] * reach);
    let hit = fluid_world::require_contact()
        .ok()?
        .source_outline(action.world, eye, end)?;
    if !hit.hit || !source(action.world, hit.block) {
        return None;
    }
    place(
        action.world,
        player,
        action.main_hand,
        action.stack_nbt,
        hit.block,
    )
}

fn place(
    world: World<'_>,
    player: entities::Entity<'_>,
    main_hand: bool,
    stack: &[u8],
    clicked: Pos,
) -> Option<()> {
    let ids = states()?;
    let pos = if source(world, clicked) {
        Pos {
            y: clicked.y + 1,
            ..clicked
        }
    } else {
        clicked
    };
    let state = world.block_state(pos)?;
    let next = if let Some(i) = ids.iter().position(|&s| s == state) {
        if i % 4 == 3 {
            return None;
        }
        ids[i + 1]
    } else {
        if pos.y == clicked.y
            || !matches!(
                CONTENT.get()?.describe_state(state)?.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
        {
            return None;
        }
        // The first flower faces opposite the player. Stacking preserves it.
        let yaw = player.view()?.yaw;
        let direction = ((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
        ids[direction * 4]
    };
    let slot = if main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let replacement = if mobs::require().ok()?.game_mode(player)? == 1 {
        stack.to_vec()
    } else {
        crate::change_count(stack, -1)?
    };
    let edit = SlotEdit {
        slot,
        expected: stack,
        replacement: &replacement,
    };
    let cell = CellEdit {
        position: pos,
        state,
        incarnation: 0,
        expected: None,
        replacement_state: next,
        replacement: None,
    };
    if !multi_entity_cas::require_player_cells()
        .ok()?
        .compare(world, player, &[edit], &[cell], &[])
    {
        return None;
    }
    if let Ok(fx) = effects::require() {
        fx.play_sound(
            world,
            center(clicked),
            "minecraft:block.pink_petals.place",
            abi::SOUND_PLAYERS,
            1.0,
            1.0,
        );
    }
    Some(())
}

pub(crate) fn bonemeal(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some(ids) = states() else {
        return false;
    };
    let Some(i) = ids.iter().position(|&s| s == state) else {
        return false;
    };
    if i % 4 != 3 {
        return world.compare_state(pos, state, ids[i + 1]);
    }
    let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({"id":ITEM,"count":1i32})) else {
        return false;
    };
    crate::renewable_spore_blossoms::pop_resource(world, center(pos), &stack)
}
