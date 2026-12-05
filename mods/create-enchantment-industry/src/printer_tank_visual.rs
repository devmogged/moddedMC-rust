//! The release PrinterRenderer's bounded fluid volume. Uses the companion's
//! generic animated-atlas fluid box rather than a solid item or block carrier.
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::World,
    stacks::{Displays, ItemDisplay},
};
use std::collections::HashMap;

type Tag = HashMap<String, Value>;
const HALF_WIDTH: f32 = 5.5 / 16.;
const BOTTOM: f64 = 2.5 / 16.;
const TOP: f64 = 13.5 / 16.;

#[derive(Clone, PartialEq)]
struct Material {
    sprite: String,
    color: i32,
    water: bool,
    emissive: bool,
    lighter: bool,
    potion: Option<Value>,
}

fn material(fluid: &Tag) -> Option<Material> {
    let Value::String(id) = fluid.get("id")? else {
        return None;
    };
    let (texture, color, lighter) = match id.as_str() {
        "minecraft:water" => ("minecraft:block/water_still".into(), 0xffffff, false),
        "minecraft:lava" => ("minecraft:block/lava_still".into(), 0xffffff, false),
        _ => {
            if let Some(native) = moddedmc_api::fluid_world::require_native()
                .ok()
                .and_then(|api| api.definition(id))
            {
                (
                    native.still_texture,
                    native.properties.tint_rgb as i32,
                    native.properties.density < 0,
                )
            } else {
                let (namespace, path) = id.split_once(':')?;
                let path = path.strip_prefix("flowing_").unwrap_or(path);
                (format!("{namespace}:fluid/{path}_still"), 0xffffff, false)
            }
        }
    };
    let (namespace, path) = texture.split_once(':')?;
    let sprite = if path.starts_with("block/") {
        texture.clone()
    } else {
        format!("{namespace}:block/moddedmc/fluid/{path}")
    };
    let potion = match fluid.get("components") {
        Some(Value::Compound(components)) if id == "create:potion" => {
            components.get("minecraft:potion_contents").cloned()
        }
        _ => None,
    };
    Some(Material {
        sprite,
        color,
        water: id == "minecraft:water",
        // The released experience fluid type emits 15 light.
        emissive: matches!(
            id.as_str(),
            "minecraft:lava"
                | "create_enchantment_industry:experience"
                | "create_enchantment_industry:flowing_experience"
        ),
        lighter,
        potion,
    })
}

fn height(level: f32) -> f32 {
    if level <= 0. {
        0.
    } else {
        level.clamp(0.175, 1.) * (11. / 16.)
    }
}

fn chase(current: f32, target: f32) -> f32 {
    if (current - target).abs() < 1e-5 {
        target
    } else {
        current + (target - current) * 0.25
    }
}

fn box_stack(material: &Material, height: f32) -> Option<Vec<u8>> {
    let mut segment = fastnbt::nbt!({
        "sprite": material.sprite.clone(),
        "color": material.color,
        "water_tint": i8::from(material.water),
        "emissive": i8::from(material.emissive),
        "x0": -HALF_WIDTH,
        "x1": HALF_WIDTH,
    });
    if let Some(potion) = &material.potion
        && let Value::Compound(fields) = &mut segment
    {
        fields.insert("potion_contents".into(), potion.clone());
    }
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {"minecraft:custom_data": {
            "moddedmc:display_light_exterior": 1i8,
            "moddedmc:fluid_box": {"height": height, "depth": HALF_WIDTH, "segments": vec![segment]}
        }}
    }))
    .ok()
}

fn pose(pos: Pos, lighter: bool) -> ItemDisplay {
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + if lighter { TOP } else { BOTTOM },
            f64::from(pos.z) + 0.5,
        ],
        // A floating fluid fills downward from the top of the tank.
        rotation: if lighter {
            [1., 0., 0., 0.]
        } else {
            [0., 0., 0., 1.]
        },
        scale: 1.,
        context: 0,
        interpolation: 0,
    }
}

struct Shown {
    id: i32,
    material: Material,
    height: f32,
}

#[derive(Default)]
pub(super) struct TankVisual {
    level: Option<f32>,
    rendered: Option<Material>,
    shown: Option<Shown>,
}

impl TankVisual {
    pub(super) fn clear(&mut self, world: World<'_>, displays: Displays) {
        if let Some(shown) = self.shown.take() {
            displays.remove(world, shown.id);
        }
    }

    pub(super) fn tick(
        &mut self,
        world: World<'_>,
        displays: Displays,
        pos: Pos,
        data: Option<&Tag>,
    ) {
        let fluid = data.and_then(crate::printer::fluid);
        let target = fluid.and_then(crate::printer::amount).unwrap_or(0) as f32
            / crate::printer_config::capacity() as f32;
        if target > 0. {
            self.rendered = fluid.and_then(material);
        }
        let level = chase(self.level.unwrap_or(target), target);
        self.level = Some(level);
        let h = height(level);
        let Some(material) = self.rendered.as_ref().filter(|_| h > 0.) else {
            self.clear(world, displays);
            self.rendered = None;
            return;
        };
        if self
            .shown
            .as_ref()
            .is_some_and(|s| s.material == *material && s.height == h)
        {
            return;
        }
        let Some(bytes) = box_stack(material, h) else {
            return;
        };
        let pose = pose(pos, material.lighter);
        if let Some(shown) = &mut self.shown {
            if (shown.material.lighter == material.lighter
                || displays.update(world, shown.id, &pose))
                && displays.set_item(world, shown.id, &bytes)
            {
                shown.material = material.clone();
                shown.height = h;
                return;
            }
            displays.remove(world, shown.id);
        }
        self.shown = displays.spawn_item(world, &bytes, &pose).map(|id| Shown {
            id,
            material: material.clone(),
            height: h,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_minimum_and_full_tank_geometry() {
        assert_eq!(height(0.), 0.);
        assert_eq!(height(0.01), 0.175 * 0.6875);
        assert_eq!(height(0.5), 0.34375);
        assert_eq!(height(1.), 0.6875);
        assert_eq!(HALF_WIDTH * 2., 0.6875);
        let pos = Pos { x: 3, y: 10, z: 5 };
        assert_eq!(pose(pos, false).position, [3.5, 10.15625, 5.5]);
        assert_eq!(pose(pos, true).position, [3.5, 10.84375, 5.5]);
        assert_eq!(pose(pos, true).rotation, [1., 0., 0., 0.]);
    }

    #[test]
    fn released_exponential_fill_and_empty_chase() {
        assert_eq!(chase(0., 1.), 0.25);
        assert_eq!(chase(0.25, 1.), 0.4375);
        assert_eq!(chase(1., 0.), 0.75);
        let mut level = 1.;
        for _ in 0..60 {
            level = chase(level, 0.);
        }
        assert_eq!(level, 0.);
    }
}
