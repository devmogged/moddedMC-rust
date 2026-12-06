//! Completion cues from the CEI 2.5.4 Blaze block entities.
use crate::{blaze_automation::Machine, enchanting::LegacyRandom};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    effects::{self, Effects, SOUND_BLOCKS},
};
use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    sync::OnceLock,
};

static EFFECTS: OnceLock<Effects> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TickOutcome {
    Idle,
    Changed,
    Completed,
    Strike,
}

impl TickOutcome {
    pub(super) fn changed(self) -> bool {
        self != Self::Idle
    }
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = EFFECTS.set(effects::require()?);
    Ok(())
}

fn pitch(rng: &mut LegacyRandom) -> f32 {
    0.9 + rng.float() * 0.1
}

fn velocity(rng: &mut LegacyRandom) -> [f64; 3] {
    let mut v = std::array::from_fn(|_| f64::from(rng.float() * 2. - 1.));
    v[1] = v[1].abs();
    v
}

pub(super) fn template_changed(world: World<'_>, pos: Pos, removed: bool) {
    if let Some(&effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5),
            if removed {
                "minecraft:entity.item_frame.remove_item"
            } else {
                "minecraft:entity.item_frame.add_item"
            },
            SOUND_BLOCKS,
            0.25,
            0.1,
        );
    }
}

pub(super) fn template_denied(world: World<'_>, player_pos: [f64; 3]) {
    if let Some(&effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            player_pos.map(|n| n.floor() + 0.5),
            "create:deny",
            SOUND_BLOCKS,
            1.,
            1.,
        );
    }
}

pub(super) fn completed(world: World<'_>, pos: Pos, machine: Machine) {
    let Some(&effects) = EFFECTS.get() else {
        return;
    };
    let mut rng = LegacyRandom::new(RandomState::new().build_hasher().finish() as i64);
    let mut center = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
    let sound = if machine == Machine::Forger {
        "minecraft:block.anvil.use"
    } else {
        "minecraft:block.enchantment_table.use"
    };
    effects.play_sound(world, center, sound, SOUND_BLOCKS, 1., pitch(&mut rng));
    if machine == Machine::Classic {
        center[1] += 1.;
        // A zero count uses the supplied offset as a single particle's
        // directional velocity. The source emits twenty upward-moving
        // enchant particles at this point. The API cannot force visibility.
        for _ in 0..20 {
            effects.particles(
                world,
                "minecraft:enchant",
                center,
                velocity(&mut rng),
                1.,
                0,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_pitch_and_particle_velocity_bounds() {
        let mut rng = LegacyRandom::new(69);
        for _ in 0..1000 {
            assert!((0.9..1.).contains(&pitch(&mut rng)));
            let [x, y, z] = velocity(&mut rng);
            assert!((-1.0..=1.0).contains(&x));
            assert!((0.0..=1.0).contains(&y));
            assert!((-1.0..=1.0).contains(&z));
        }
    }
}
