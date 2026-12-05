//! Release barbed wire placement and contact damage.
//! Uses the native transient makeStuckInBlock multiplier.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, Place, Placement, State, World, WorldExtension},
    effects::{self, Effects, SOUND_BLOCKS},
    entities::{self, ENTITY_LIVING, ENTITY_PLAYER, Entity},
};
use std::sync::OnceLock;

const ID: &str = "createaddition:barbed_wire";
const FACES: [&str; 4] = ["north", "east", "south", "west"];
static CONTENT: OnceLock<Content> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static STUCK: OnceLock<entities::StuckMovement> = OnceLock::new();
static STATES: OnceLock<Vec<u32>> = OnceLock::new();

fn props(face: usize, vertical: bool, wet: bool) -> String {
    format!(
        "facing={},vertical={vertical},waterlogged={wet}",
        FACES[face]
    )
}

fn variants() -> impl Iterator<Item = (usize, bool, bool)> {
    (0..4).flat_map(|face| {
        [false, true].into_iter().flat_map(move |vertical| {
            [false, true]
                .into_iter()
                .map(move |wet| (face, vertical, wet))
        })
    })
}

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::FluidId)?;
    content.require_block_material()?;
    moddedmc_api::block_physics::require()?;
    let _ = CONTENT.set(content);
    let _ = EFFECTS.set(effects::require()?);
    entities::require()?;
    let _ = STUCK.set(entities::require_stuck_movement()?);
    Ok(())
}

pub fn handles_state(state: u32) -> bool {
    STATES
        .get_or_init(|| {
            variants()
                .filter_map(|(face, vertical, wet)| {
                    CONTENT
                        .get()?
                        .state(&format!("{ID}[{}]", props(face, vertical, wet)))
                })
                .collect()
        })
        .contains(&state)
}

fn facing(yaw: f32, clicked: u8, sneak: bool) -> (usize, bool) {
    match clicked {
        2 => (2, true),
        3 => (0, true),
        4 => (1, true),
        5 => (3, true),
        _ => {
            let direction = ((yaw / 90.0 + 0.5).floor() as i32 + 2).rem_euclid(4) as usize;
            ((direction + usize::from(sneak)) % 4, false)
        }
    }
}

pub fn place(p: Placement<'_>) -> Option<u32> {
    let (face, vertical) = facing(p.yaw, p.face, p.sneak);
    let wet = p.world.fluid_id(p.position).as_deref() == Some("minecraft:water");
    CONTENT
        .get()?
        .state(&format!("{ID}[{}]", props(face, vertical, wet)))
}

pub fn register(reg: &mut Registry<'_>, placement: Place) -> Result<(), RegistrationError> {
    let content = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let properties: Vec<_> = variants().map(|(f, v, w)| props(f, v, w)).collect();
    let states: Vec<_> = variants()
        .zip(&properties)
        .map(|((face, vertical, wet), properties)| State {
            properties,
            physical: if wet {
                "minecraft:glow_lichen[waterlogged=true]"
            } else {
                "minecraft:cobweb"
            },
            model: "createaddition:block/barbed_wire/block",
            rotating_model: "",
            x: if vertical { 90 } else { 0 },
            y: ([180, 270, 0, 90][face] + if vertical { 0 } else { 90 }) % 360,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[],
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Barbed Wire",
            entity: "",
            item_model: "createaddition:item/barbed_wire",
            states: &states,
        },
        Some(placement),
    )?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:cobweb",
            hardness: Some(4.0),
            map_color: None,
        },
    )?;
    // CABlocks starts from COBWEB, requires a correct tool and sets strength(4).
    moddedmc_api::block_physics::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(reg, ID, 4.0, 4.0, true, "minecraft:cobweb")?;
    entities::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_entity_inside(reg, inside)
}

fn inside(world: World<'_>, _: Pos, state: u32, entity: Entity<'_>) {
    if !handles_state(state) {
        return;
    }
    if let Some(stuck) = STUCK.get() {
        stuck.apply(entity, state, [0.25, 0.05, 0.25]);
    }
    let (Some(view), Some(old)) = (entity.view(), entity.previous_position()) else {
        return;
    };
    if view.kind & (ENTITY_LIVING | ENTITY_PLAYER) != 0
        && view
            .position
            .iter()
            .zip(old)
            .any(|(a, b)| (a - b).abs() > 0.0)
        && entity.hurt(
            "createaddition:barbed_wire",
            crate::config::get().barbed_wire_damage as f32,
        )
        && let Some(effects) = EFFECTS.get()
    {
        effects.play_sound(
            world,
            view.position,
            "minecraft:entity.player.hurt_sweet_berry_bush",
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_placement_and_state_count() {
        assert_eq!(variants().count(), 16);
        assert_eq!(facing(0.0, 1, false), (2, false));
        assert_eq!(facing(0.0, 1, true), (3, false));
        assert_eq!(facing(90.0, 0, false), (3, false));
        assert_eq!(facing(0.0, 4, false), (1, true));
    }
}
