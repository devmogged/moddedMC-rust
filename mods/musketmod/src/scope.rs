//! Local camera leases for the scoped musket.
use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, client_presentation,
    content::World,
    entities::Entity,
    equipment,
    player_actions::{self, ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED},
};

const SCOPE: &str = "musketmod:scope";
const SCOPED_MUSKET: &str = "musketmod:musket_with_scope";
const LEASE_TICKS: u16 = 8;

static PRESENTATION: OnceLock<client_presentation::Presentation> = OnceLock::new();
static EQUIPMENT: OnceLock<equipment::Equipment> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    player_actions::require()?;
    let equipment = equipment::require()?;
    equipment.require_living_hands()?;
    let _ = EQUIPMENT.set(equipment);
    let _ = PRESENTATION.set(client_presentation::require()?);
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    player_actions::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(
            registry,
            SCOPE,
            "Aim through scope",
            "key.keyboard.z",
            ACTION_PRESSED | ACTION_HELD | ACTION_RELEASED,
            aim,
        )
}

fn aim(world: World<'_>, entity: Entity<'_>, _: &str, phase: u8) {
    let (Some(presentation), Some(equipment), Some(player)) =
        (PRESENTATION.get(), EQUIPMENT.get(), entity.as_player())
    else {
        return;
    };
    // A lease expires if the input stream stops, such as when opening a screen.
    if phase == ACTION_RELEASED {
        presentation.set_fov(&player, 1.0, 0);
        return;
    }
    if equipment.living_held_item(entity, true).as_deref() != Some(SCOPED_MUSKET)
        || !equipment
            .living_held_stack(entity, true)
            .is_some_and(|stack| ready(&stack))
        || !crate::projectiles::can_use(world, entity, false)
    {
        return;
    }
    presentation.set_fov(
        &player,
        scale(crate::config::get().scope_zoom as f32),
        LEASE_TICKS,
    );
}

fn ready(stack: &[u8]) -> bool {
    let Ok(Value::Compound(stack)) = fastnbt::from_bytes::<Value>(stack) else {
        return false;
    };
    let Some(Value::Compound(components)) = stack.get("components") else {
        return false;
    };
    let Some(Value::Compound(data)) = components.get("minecraft:custom_data") else {
        return false;
    };
    let Some(Value::ByteArray(data)) = data.get("moddedmc:data") else {
        return false;
    };
    let data: Vec<u8> = data.iter().map(|&byte| byte as u8).collect();
    crate::reload_state(Some(&data)) == crate::ReloadState::Loaded
}

fn scale(zoom: f32) -> f32 {
    (1.0 / zoom).clamp(0.05, 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_zoom_to_a_finite_supported_lease_scale() {
        assert_eq!(scale(3.0), 1.0 / 3.0);
        assert_eq!(scale(f32::MIN_POSITIVE), 4.0);
        assert_eq!(scale(f32::MAX), 0.05);
    }
}
