//! Shared 1.21.1 throwable flight. Keep the original Dune Sentinel save layout.

use moddedmc_api::{
    content::World, entities::Entity, mobs::EffectProjectileContact, native_entity::Event,
};

use crate::{EFFECTS, MOBS};

const DISPERSION: f64 = 0.0172275;

#[derive(Clone, Copy, Default)]
pub struct Flight {
    pub owner: [u8; 16],
    pub velocity: [f64; 3],
    pub left_owner: bool,
}

impl Flight {
    pub const LEN: usize = 46;

    pub fn encode(self, payload: &[u8; 5]) -> [u8; Self::LEN] {
        let mut data = [0; Self::LEN];
        data[..5].copy_from_slice(payload);
        data[5..21].copy_from_slice(&self.owner);
        for (chunk, velocity) in data[21..45]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(self.velocity)
        {
            chunk.copy_from_slice(&velocity.to_le_bytes());
        }
        data[45] = u8::from(self.left_owner);
        data
    }

    pub fn decode(data: &[u8], payload: &[u8; 5]) -> Option<Self> {
        if data.len() != Self::LEN || !data.starts_with(payload) || data[45] > 1 {
            return None;
        }
        let velocity = std::array::from_fn(|axis| {
            let start = 21 + axis * 8;
            f64::from_le_bytes(data[start..start + 8].try_into().unwrap_or_default())
        });
        if !velocity.into_iter().all(f64::is_finite) {
            return None;
        }
        Some(Self {
            owner: data[5..21].try_into().ok()?,
            velocity,
            left_owner: data[45] != 0,
        })
    }

    pub fn shoot(
        world: World<'_>,
        owner: Entity<'_>,
        direction: [f64; 3],
        speed: f64,
        uncertainty: f64,
    ) -> Option<Self> {
        let owner = MOBS.get()?.uuid(owner)?;
        let norm = direction.into_iter().map(|n| n * n).sum::<f64>().sqrt();
        if !norm.is_finite() || norm < 1e-5 {
            return None;
        }
        let velocity = direction.map(|n| {
            let triangle = world.random_double().unwrap_or_default()
                - world.random_double().unwrap_or_default();
            (n / norm + triangle * DISPERSION * uncertainty) * speed
        });
        Some(Self {
            owner,
            velocity,
            left_owner: false,
        })
    }

    // 1.21.1 sweeps the current velocity before drag and gravity. Impacts
    // originate at the pre-step position, even when the hit is farther ahead.
    pub fn step(
        &mut self,
        event: &Event<'_>,
        gravity: f64,
        filter: impl Fn(Entity<'_>) -> bool,
    ) -> Option<Step> {
        let projectile = event.actor.entity;
        let world = event.world;
        let view = projectile.view()?;
        let body = projectile.body()?;
        if view.position[1] < f64::from(world.min_y()? - 64) {
            return None;
        }
        let mobs = MOBS.get()?;
        let effects = EFFECTS.get()?;
        let owner = mobs.by_uuid(world, &self.owner).unwrap_or(-1);
        if !self.left_owner {
            let min = std::array::from_fn(|i| body.min[i] + self.velocity[i].min(0.) - 1.);
            let max = std::array::from_fn(|i| body.max[i] + self.velocity[i].max(0.) + 1.);
            self.left_owner = effects.projectile_left_owner(world, owner, min, max);
        }
        let wet = projectile.water_contact().is_some_and(|(water, ..)| water);
        let contact =
            mobs.step_effect_projectile_contact(projectile, self.velocity, 0.3, |target| {
                filter(target)
                    && effects.projectile_can_hit(world, owner, target.id(), self.left_owner)
            })?;
        if matches!(contact, EffectProjectileContact::Miss(_)) {
            let inertia = if wet { 0.8_f32 } else { 0.99_f32 };
            self.velocity = self.velocity.map(|value| value * f64::from(inertia));
            self.velocity[1] -= gravity;
        }
        Some(Step {
            owner,
            origin: view.position,
            contact,
            wet,
        })
    }
}

pub struct Step {
    pub owner: i32,
    pub origin: [f64; 3],
    pub contact: EffectProjectileContact,
    pub wet: bool,
}
