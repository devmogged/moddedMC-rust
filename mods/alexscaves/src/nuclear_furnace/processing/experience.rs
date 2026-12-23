//! The release accrues recipe IDs, and the result slot pays their current XP.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{content::World, entities, mobs};

use super::{Stack, recipes};

const FIELD: &str = "RecipesUsed";
pub(super) type Claims = HashMap<String, Value>;

pub(super) fn completed(nbt: &mut Stack, id: &str) {
    let field = nbt
        .entry(FIELD.into())
        .or_insert_with(|| Value::Compound(Claims::new()));
    if !matches!(field, Value::Compound(_)) {
        *field = Value::Compound(Claims::new());
    }
    if let Value::Compound(entries) = field {
        let entry = entries.entry(id.into()).or_insert(Value::Int(0));
        *entry = match entry {
            Value::Int(count) => Value::Int((*count).max(0).saturating_add(1)),
            _ => Value::Int(1),
        };
    }
}

pub(super) fn take(nbt: &mut Stack) -> Option<Claims> {
    match nbt.get_mut(FIELD)? {
        Value::Compound(values) if !values.is_empty() => Some(std::mem::take(values)),
        _ => None,
    }
}

pub(super) fn position(world: World<'_>, player: [u8; 16]) -> Option<[f64; 3]> {
    entities::require()
        .ok()?
        .with_entity_uuid(world, player, |_, entity| {
            let pos = entity.as_player()?.position();
            Some([pos.x, pos.y, pos.z])
        })?
}

fn points(count: i32, rate: f32, sample: impl FnOnce() -> f64) -> u32 {
    if count <= 0 || !rate.is_finite() || rate <= 0.0 {
        return 0;
    }
    let exact = count as f32 * rate;
    let whole = exact.floor();
    let fraction = f64::from(exact - whole);
    let whole = (whole as u32).min(i32::MAX as u32);
    if fraction > 0.0 && sample() < fraction {
        whole.saturating_add(1).min(i32::MAX as u32)
    } else {
        whole
    }
}

pub(super) fn award(world: World<'_>, pos: [f64; 3], claims: Claims) {
    let Ok(mobs) = mobs::require() else { return };
    for (id, value) in claims {
        let Value::Int(count) = value else { continue };
        let Some(rate) = recipes::experience(world, &id) else {
            continue;
        };
        let amount = points(count, rate, || world.random_double().unwrap_or(1.0));
        if amount != 0 {
            let _ = mobs.award_experience(world, pos, amount);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_fractional_remainder_can_roll_one_more() {
        assert_eq!(points(3, 7.0, || panic!("integer payout has no roll")), 21);
        assert_eq!(points(3, 0.5, || 0.49), 2);
        assert_eq!(points(3, 0.5, || 0.5), 1);
        assert_eq!(points(0, 0.5, || panic!("nothing earned")), 0);
    }

    #[test]
    fn persisted_counts_are_taken_only_once_without_changing_other_fields() {
        let mut nbt = Stack::from([("Waste".into(), Value::Int(100))]);
        for id in ["mod:a", "mod:b", "mod:a"] {
            completed(&mut nbt, id);
        }
        let mut nbt: Stack = fastnbt::from_bytes(&fastnbt::to_bytes(&nbt).unwrap()).unwrap();
        let values = take(&mut nbt).unwrap();
        assert_eq!(values["mod:a"], Value::Int(2));
        assert_eq!(values["mod:b"], Value::Int(1));
        assert_eq!(nbt["Waste"], Value::Int(100));
        assert!(take(&mut nbt).is_none());
    }
}
