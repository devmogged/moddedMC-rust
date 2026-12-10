//! Observe native living deaths and add independent spawn-at-location drops.

use std::sync::OnceLock;

use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, Entity},
    guard, require_interface,
};

pub struct Death<'a> {
    pub world: World<'a>,
    pub victim: Entity<'a>,
    /// The projectile or entity delivering the hit, if still loaded.
    pub direct: Option<Entity<'a>>,
    /// The responsible entity (e.g. the projectile's shooter), if still loaded.
    pub causing: Option<Entity<'a>>,
    pub damage_type: Option<&'a str>,
}

/// Return the additional saved stacks to spawn at the victim's position.
pub type Observer = fn(Death<'_>) -> Vec<Vec<u8>>;
static OBSERVER: OnceLock<Observer> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct LivingDeath(&'static abi::LivingDeathV1);

pub fn require() -> Result<LivingDeath, InterfaceUnavailable> {
    // SAFETY: this is the published v1 table.
    let table = unsafe { require_interface(abi::LIVING_DEATH, 1) }?;
    content::require()?;
    entities::require()?;
    Ok(LivingDeath(table))
}

unsafe extern "C" fn observe(
    world: abi::WorldRef,
    victim: abi::EntityRef,
    direct: abi::EntityRef,
    causing: abi::EntityRef,
    damage: abi::Str,
    drops: abi::Sink,
) {
    guard("living death", (), || {
        let (Some(world), Some(victim), Some(observer)) = (
            World::borrowed(world),
            Entity::borrowed(victim),
            OBSERVER.get(),
        ) else {
            return;
        };
        // SAFETY: the host lends the damage name during this call.
        let damage = unsafe { damage.str() };
        let stacks = observer(Death {
            world,
            victim,
            direct: Entity::borrowed(direct),
            causing: Entity::borrowed(causing),
            damage_type: (!damage.is_empty()).then_some(damage),
        });
        for (index, stack) in stacks.iter().enumerate() {
            // SAFETY: the host copies/decodes the stack during the sink call.
            unsafe { (drops.put)(drops.ctx, index as u64, abi::Str::new(stack)) };
        }
    });
}

impl LivingDeath {
    /// Subscribe once per mod. The observer runs before native death loot,
    /// independent of the mob-loot gamerule. Up to 64 valid stacks per event
    /// are accepted; invalid output rejects that observer's entire batch.
    /// Different victims may die concurrently. Handles are callback-local.
    pub fn subscribe(
        self,
        reg: &mut Registry<'_>,
        observer: Observer,
    ) -> Result<(), RegistrationError> {
        OBSERVER
            .set(observer)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration is live for this call and the mod stays loaded.
        RegistrationError::from_code(unsafe { (self.0.subscribe)(reg.reg, observe) })
    }
}
