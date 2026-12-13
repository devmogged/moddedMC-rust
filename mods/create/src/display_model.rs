//! A transient display of an item model from the server resource pack.
use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    stacks::{self, ItemDisplay, ItemInterpolation},
};
use std::sync::OnceLock;

use crate::DISPLAYS;

static INTERPOLATION: OnceLock<ItemInterpolation> = OnceLock::new();

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = INTERPOLATION.set(stacks::require_item_interpolation()?);
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ModelDisplay {
    entity: Option<i32>,
    model: String,
}

impl ModelDisplay {
    pub(crate) const fn entity_id(&self) -> Option<i32> {
        self.entity
    }

    pub(crate) fn show_shaft_half(
        &mut self,
        world: World<'_>,
        face: u8,
        spin: [f32; 4],
        shown: ItemDisplay,
        transform: impl FnOnce(ItemDisplay) -> ItemDisplay,
    ) {
        self.show(
            world,
            "create:moddedmc/parts/encased_cogwheel/shaft",
            &transform(ItemDisplay {
                rotation: crate::steam_engine::compose(spin, crate::motor_orientation(face)),
                ..shown
            }),
        );
    }

    pub(crate) fn show(&mut self, world: World<'_>, model: &str, transform: &ItemDisplay) {
        self.show_item(world, model, transform, None, || {
            let stack = fastnbt::nbt!({
                "id": "minecraft:paper",
                "count": 1i32,
                "components": {"minecraft:item_model": model}
            });
            fastnbt::to_bytes(&stack).ok()
        });
    }

    pub(crate) fn show_interpolated(
        &mut self,
        world: World<'_>,
        model: &str,
        transform: &ItemDisplay,
        duration: i32,
    ) {
        self.show_item(world, model, transform, Some(duration), || {
            let stack = fastnbt::nbt!({
                "id": "minecraft:paper",
                "count": 1i32,
                "components": {"minecraft:item_model": model}
            });
            fastnbt::to_bytes(&stack).ok()
        });
    }

    /// Exterior machine geometry may be anchored inside an opaque carrier.
    /// Ask the companion to sample neighboring world light, never fullbright.
    pub(crate) fn show_exterior(&mut self, world: World<'_>, model: &str, transform: &ItemDisplay) {
        self.show_exterior_with_duration(world, model, transform, None);
    }

    pub(crate) fn show_exterior_interpolated(
        &mut self,
        world: World<'_>,
        model: &str,
        transform: &ItemDisplay,
        duration: i32,
    ) {
        self.show_exterior_with_duration(world, model, transform, Some(duration));
    }

    fn show_exterior_with_duration(
        &mut self,
        world: World<'_>,
        model: &str,
        transform: &ItemDisplay,
        duration: Option<i32>,
    ) {
        self.show_item(world, model, transform, duration, || {
            let stack = fastnbt::nbt!({
                "id": "minecraft:paper",
                "count": 1i32,
                "components": {
                    "minecraft:item_model": model,
                    "minecraft:custom_data": {"moddedmc:display_light_exterior": 1i8}
                }
            });
            fastnbt::to_bytes(&stack).ok()
        });
    }

    pub(crate) fn show_stack(
        &mut self,
        world: World<'_>,
        model: &str,
        stack: &[u8],
        transform: &ItemDisplay,
    ) {
        self.show_item(world, model, transform, None, || Some(stack));
    }

    /// Select an alternate mesh only for a viewer in the specified mount's
    /// first-person camera. The carrier and its transform remain shared.
    pub(crate) fn show_mounted_mesh(
        &mut self,
        world: World<'_>,
        model: &str,
        alternative: &str,
        mount: Option<i32>,
        transform: &ItemDisplay,
    ) {
        let Some(mount) = mount else {
            self.show_interpolated(world, model, transform, 1);
            return;
        };
        let key = format!("{model}@{mount}");
        self.show_item(world, &key, transform, Some(1), || {
            fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper",
                "count": 1i32,
                "components": {
                    "minecraft:item_model": model,
                    "minecraft:custom_data": {
                        "moddedmc:mounted_mesh": {"mount": mount, "model": alternative}
                    }
                }
            }))
            .ok()
        });
    }

    pub(crate) fn show_item<B: AsRef<[u8]>>(
        &mut self,
        world: World<'_>,
        model: &str,
        transform: &ItemDisplay,
        duration: Option<i32>,
        stack: impl FnOnce() -> Option<B>,
    ) {
        let Some(displays) = DISPLAYS.get() else {
            return;
        };
        let live = self.entity.filter(|&entity| match duration {
            Some(duration) => INTERPOLATION
                .get()
                .is_some_and(|api| api.update(world, entity, transform, duration)),
            None => displays.update(world, entity, transform),
        });
        if live.is_some() && model == self.model {
            return;
        }
        let Some(stack) = stack() else {
            return;
        };
        if let Some(entity) = live {
            if displays.set_item(world, entity, stack.as_ref()) {
                model.clone_into(&mut self.model);
            }
        } else {
            self.entity = displays.spawn_item(world, stack.as_ref(), transform);
            model.clone_into(&mut self.model);
        }
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        if let (Some(displays), Some(entity)) = (DISPLAYS.get(), self.entity.take()) {
            displays.remove(world, entity);
        }
    }
}
