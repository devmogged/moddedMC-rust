//! Shared client-only fluid geometry for native vessel displays.
use fastnbt::Value;

use super::pipe_connection::FluidStack;

pub(crate) fn segment(fluid: &FluidStack, x0: f32, x1: f32) -> Value {
    let (sprite, color, biome_water, emissive) = fluid_material(&fluid.id);
    let mut segment = fastnbt::nbt!({
        "sprite": sprite, "color": color, "water_tint": i8::from(biome_water),
        "emissive": i8::from(emissive), "x0": x0, "x1": x1,
    });
    if fluid.id == "create:potion"
        && let Some(Value::Compound(components)) = &fluid.components
        && let Some(contents) = components.get("minecraft:potion_contents")
        && let Value::Compound(fields) = &mut segment
    {
        fields.insert("potion_contents".into(), contents.clone());
    }
    segment
}

pub(crate) fn stack(height: f32, depth: f32, segments: Vec<Value>) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {"minecraft:custom_data": {
            "moddedmc:display_light_above": 1i8,
            "moddedmc:fluid_box": {"height": height, "depth": depth, "segments": segments}
        }}
    }))
    .ok()
}

fn fluid_material(id: &str) -> (String, i32, bool, bool) {
    match id {
        "minecraft:water" => ("minecraft:block/water_still".into(), 0xffffff, true, false),
        "minecraft:lava" => ("minecraft:block/lava_still".into(), 0xffffff, false, true),
        _ => {
            let native = moddedmc_api::fluid_world::require_native()
                .ok()
                .and_then(|native| native.definition(id));
            let (texture, color) = if let Some(native) = native {
                (native.still_texture, native.properties.tint_rgb as i32)
            } else {
                // Virtual Create fluids have no world state. Their released still sprites
                // are loaded through the pack's fluid sprite catalog.
                let id = if id == "minecraft:milk" {
                    "create:milk"
                } else {
                    id
                };
                let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", "water"));
                (format!("{namespace}:fluid/{path}_still"), 0xffffff)
            };
            let sprite = texture.split_once(':').map_or_else(
                || texture.clone(),
                |(namespace, path)| {
                    if path.starts_with("block/") {
                        texture.clone()
                    } else {
                        format!("{namespace}:block/moddedmc/fluid/{path}")
                    }
                },
            );
            (sprite, color, false, false)
        }
    }
}
