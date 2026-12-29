//! NetherBrickFenceGateModule and the three WoodSetHandler fence gates.
use moddedmc_api::{
    RegistrationError, Registry,
    abi::CollisionBox,
    block_fire,
    block_physics::BlockPhysics,
    content::{Block, Content, State, VanillaFenceGateSelectors},
};

use crate::{BlockSpec, IDENTITY, configure_block, module_enabled, vertical_planks};

struct Gate {
    module: &'static str,
    spec: BlockSpec,
}

const GATES: [Gate; 4] = [
    Gate {
        module: "nether-brick-fence-gate.json",
        spec: BlockSpec {
            path: "nether_brick_fence_gate",
            display_name: "Nether Brick Fence Gate",
            physical: "minecraft:crimson_fence_gate",
            material_template: "minecraft:nether_brick_fence",
            sound_from: "minecraft:nether_brick_fence",
            map_color: "nether",
            hardness: 2.0,
            blast_resistance: 6.0,
            tool_required: true,
            pillar: false,
        },
    },
    Gate {
        module: "ancient-wood.json",
        spec: wood_gate("ancient_fence_gate", "Ashen Fence Gate", "terracotta_white"),
    },
    Gate {
        module: "azalea-wood.json",
        spec: wood_gate(
            "azalea_fence_gate",
            "Azalea Fence Gate",
            "color_light_green",
        ),
    },
    Gate {
        module: "blossom-trees.json",
        spec: wood_gate("blossom_fence_gate", "Trumpet Fence Gate", "color_red"),
    },
];

const fn wood_gate(
    path: &'static str,
    display_name: &'static str,
    map_color: &'static str,
) -> BlockSpec {
    BlockSpec {
        path,
        display_name,
        physical: "minecraft:oak_fence_gate",
        material_template: "minecraft:oak_fence_gate",
        sound_from: "minecraft:oak_fence_gate",
        map_color,
        hardness: 2.0,
        blast_resistance: 3.0,
        tool_required: false,
        pillar: false,
    }
}

const FACINGS: [(&str, i16); 4] = [("north", 180), ("east", 270), ("south", 0), ("west", 90)];

fn gate_box(y: i16, height: f64) -> CollisionBox {
    let (x, z) = if matches!(y, 90 | 270) {
        ([6.0 / 16.0, 10.0 / 16.0], [0.0, 1.0])
    } else {
        ([0.0, 1.0], [6.0 / 16.0, 10.0 / 16.0])
    };
    CollisionBox {
        min: [x[0], 0.0, z[0]],
        max: [x[1], height, z[1]],
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for gate in GATES.iter().filter(|gate| module_enabled(gate.module)) {
        let spec = &gate.spec;
        let id = format!("quark:{}", spec.path);
        let mut variants = Vec::with_capacity(32);
        for (facing, (_, y)) in FACINGS.into_iter().enumerate() {
            for in_wall in [false, true] {
                for open in [false, true] {
                    let wall_suffix = if in_wall { "_wall" } else { "" };
                    let open_suffix = if open { "_open" } else { "" };
                    let model = format!("quark:block/{}{wall_suffix}{open_suffix}", spec.path);
                    for powered in [false, true] {
                        let row =
                            VanillaFenceGateSelectors::for_state(facing, in_wall, open, powered);
                        variants.push((
                            row.properties,
                            row.physical(spec.physical),
                            model.clone(),
                            y,
                            open,
                            in_wall,
                        ));
                    }
                }
            }
        }
        let states: Vec<_> = variants
            .iter()
            .map(|(props, physical, model, y, _, _)| State {
                properties: props,
                physical: physical.as_ref(),
                model,
                rotating_model: "",
                x: 0,
                y: *y,
                orientation: IDENTITY,
                shape: &[],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: spec.display_name,
                entity: "",
                item_model: &format!("quark:item/{}", spec.path),
                states: &states,
            },
            None,
        )?;
        configure_block(content, physics, registry, &id, spec)?;
        for (props, _, _, y, open, in_wall) in variants {
            let outline = [gate_box(y, if in_wall { 13.0 / 16.0 } else { 1.0 })];
            let closed = [gate_box(y, 1.5)];
            let collision = if open { &[][..] } else { &closed[..] };
            content.set_state_shapes(
                registry,
                &format!("{id}[{props}]"),
                collision,
                &outline,
                None,
            )?;
        }
        if !spec.tool_required {
            // OldMaterials.wood() marks the gate for lava ignition.
            block_fire::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .set(registry, &id, 0, 0, true, false)?;
            vertical_planks::wood_fuel(registry, &id, 300)?;
        }
    }
    Ok(())
}
