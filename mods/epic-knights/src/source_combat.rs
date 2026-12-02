//! Release 10.18 weapon effects attached to native living damage admission.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    entities::EntitiesExtension,
    equipment::{self, SourceDamage},
};
use std::collections::HashMap;

pub fn start() -> Result<(), InterfaceUnavailable> {
    equipment::require()?.require_source_damage()?;
    moddedmc_api::entities::require()?.require_extension(EntitiesExtension::Carriers)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    equipment::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_source_damage(reg, on_damage)
}

fn profile(bytes: &[u8]) -> Option<(super::catalog::Weapon, f32)> {
    let stack: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    let (weapon, tier) = super::weapon_profile(id)?;
    let level = match stack.get("components") {
        Some(Value::Compound(components)) => match components.get("minecraft:custom_data") {
            Some(Value::Compound(data)) => match data.get(super::PENALTY_KEY) {
                Some(Value::Int(level)) if (0..=2).contains(level) => *level as u8,
                None => 0,
                _ => return None,
            },
            _ => 0,
        },
        _ => 0,
    };
    Some((weapon, super::weapon_stats(weapon, tier, level).0))
}

fn halberd_dismount(weapon: &str, base_damage: f32, damage: f32, roll: u32) -> bool {
    weapon == "concavehalberd"
        && base_damage.is_finite()
        && base_damage > 0.0
        && damage.is_finite()
        && damage > 0.0
        && roll < 20
        && (roll as f32) * (damage / base_damage) >= 14.0
}

fn on_damage(hit: SourceDamage<'_>) {
    if hit.cause.is_none() || hit.blocked > 0.0 || hit.damage_type.starts_with("magistuarmory:") {
        return;
    }
    let Some((weapon, base_damage)) = profile(hit.main_hand) else {
        return;
    };
    if hit.victim.vehicle().is_some()
        && halberd_dismount(weapon.id, base_damage, hit.amount, hit.roll20)
    {
        hit.victim.stop_riding();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_halberd_roll_uses_scaled_damage_and_exact_threshold() {
        assert!(!halberd_dismount("concavehalberd", 10.0, 10.0, 13));
        assert!(halberd_dismount("concavehalberd", 10.0, 10.0, 14));
        assert!(!halberd_dismount("concavehalberd", 10.0, 5.0, 19));
        assert!(halberd_dismount("concavehalberd", 10.0, 20.0, 7));
        assert!(!halberd_dismount("pike", 10.0, 20.0, 19));
        assert!(!halberd_dismount("concavehalberd", 0.0, 20.0, 19));
        assert!(!halberd_dismount("concavehalberd", 10.0, f32::NAN, 19));
        assert!(!halberd_dismount("concavehalberd", 10.0, 20.0, 20));
    }

    #[test]
    fn actual_held_stack_penalty_changes_attack_scale() {
        let stack = fastnbt::to_bytes(
            &fastnbt::nbt!({"id": "magistuarmory:steel_concavehalberd", "count": 1i32}),
        )
        .unwrap();
        let (_, normal) = profile(&stack).unwrap();
        let penalized = super::super::penalty_stack(&stack, true).unwrap();
        let (_, reduced) = profile(&penalized).unwrap();
        assert!(reduced < normal);
        assert!(!halberd_dismount("concavehalberd", normal, normal, 12));
        assert!(halberd_dismount("concavehalberd", reduced, normal, 12));
    }
}
