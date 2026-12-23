//! The original Licowitch Hunger V throw uses a real native splash bottle.
use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    effects::{self, SOUND_HOSTILE},
    entities::Entity,
    projectile_world::{self, NativeSplashShot},
};

use super::Target;

pub(super) const HUNGER: &str = "minecraft:hunger";
const SPLASH_POTION: &str = "minecraft:splash_potion";

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    projectile_world::require_native_splash()?;
    effects::require()?.require_effect_flags()
}

fn stack(owned_prop: Option<&'static str>) -> Option<Vec<u8>> {
    let payload = fastnbt::nbt!({
        // The paid/owned projectile interface takes a canonical saved stack,
        // including the defaults emitted by the native potion codec.
        "custom_effects": [{
            "id": HUNGER, "duration": 1800i32, "amplifier": 4i32,
            "ambient": 0i8, "show_particles": 1i8, "show_icon": 1i8
        }]
    });
    let mut components =
        std::collections::HashMap::from([("minecraft:potion_contents".into(), payload)]);
    if let Some(tag) = owned_prop {
        components.insert("minecraft:custom_data".into(), fastnbt::nbt!({tag: 1i8}));
    }
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": SPLASH_POTION, "count": 1i32, "components": Value::Compound(components)
    }))
    .ok()
}

pub(super) fn held_stack(owned_prop: &'static str) -> Option<&'static [u8]> {
    static STACK: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    STACK.get_or_init(|| stack(Some(owned_prop))).as_deref()
}

pub(super) fn throw(world: World<'_>, witch: Entity<'_>, victim: &Target) {
    static STACK: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    let (Ok(api), Some(stack), Some(view), Some(eyes)) = (
        projectile_world::require_native_splash(),
        STACK.get_or_init(|| stack(None)).as_deref(),
        witch.view(),
        witch.eye_height(),
    ) else {
        return;
    };
    let [x, y, z] = view.position;
    let dx = victim.at[0] + victim.motion[0] - x;
    let dz = victim.at[2] + victim.motion[2] - z;
    let dy = victim.eyes[1] - f64::from(1.1_f32) - y + dx.hypot(dz) * 0.2;
    let shot = NativeSplashShot {
        position: [x, y + eyes - 0.1, z],
        direction: [dx, dy, dz],
        stack,
        speed: 0.75,
        uncertainty: 8.0,
    };
    if api.throw_potion(world, witch, &shot).is_some()
        && let (Ok(sound), Some(pitch)) = (effects::require(), witch.combat_random_float())
    {
        sound.play_sound(
            world,
            view.position,
            "minecraft:entity.witch.throw",
            SOUND_HOSTILE,
            1.,
            0.8 + pitch * 0.4,
        );
    }
}
