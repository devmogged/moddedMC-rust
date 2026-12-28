//! Observe a loaded vanilla mob or initialize a native hatch before publication.

use std::sync::OnceLock;

use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi, content::World, entities::Entity,
    guard, interaction::UseMob, require_interface, s,
};

#[derive(Clone, Copy)]
pub struct NativeMobs(&'static abi::NativeMobLifecycleV1);

pub type Tick = fn(World<'_>, Entity<'_>);
static TICK: OnceLock<Tick> = OnceLock::new();

pub struct Hatch<'a> {
    pub position: [f64; 3],
    pub yaw: f32,
    pub age: i32,
    pub variant_component: &'a str,
    pub variant: &'a str,
}

pub fn require() -> Result<NativeMobs, InterfaceUnavailable> {
    // SAFETY: the host publishes the complete v1 table for this interface.
    unsafe { require_interface(abi::NATIVE_MOB_LIFECYCLE, 1) }.map(NativeMobs)
}

impl NativeMobs {
    /// Observe an actual completed native tick for one vanilla mob species.
    /// The callback is delivered in that loaded world on the serial tick.
    pub fn on_tick(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        callback: Tick,
    ) -> Result<(), RegistrationError> {
        TICK.set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registry and ID are borrowed for this registration.
        RegistrationError::from_code(unsafe { (self.0.on_tick)(reg.reg, s(kind), tick) })
    }

    /// Publish a native hatch with its exact position, yaw and variant already set.
    pub fn hatch(self, world: World<'_>, kind: &str, hatch: &Hatch<'_>) -> Option<i32> {
        let desc = abi::NativeMobHatch {
            position: abi::Vec3(hatch.position),
            yaw: hatch.yaw,
            age: hatch.age,
            appearance: abi::NativeMobAppearance {
                component: s(hatch.variant_component),
                variant: s(hatch.variant),
            },
        };
        // SAFETY: the descriptor and its strings are borrowed for this call.
        let id = unsafe { (self.0.hatch)(world.raw(), s(kind), &raw const desc) };
        (id >= 0).then_some(id)
    }

    /// Read the exact physical stack opposite this living-use callback's hand.
    pub fn opposite_hand(self, use_mob: &mut UseMob<'_>) -> Option<Vec<u8>> {
        let (player, mob) = (use_mob.player?, use_mob.mob?);
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the world, player, target, click stack and output are borrowed for this call.
        unsafe {
            (self.0.opposite_hand)(
                use_mob.world.raw(),
                player.raw(),
                mob.raw(),
                use_mob.stack.raw(),
                sink,
            )
        }
        .then_some(data)
    }

    /// Consume one matching unit from the opposite hand of this living-use callback.
    /// Requires the clicked hand and the full opposite-hand snapshot to stay current.
    pub fn consume_opposite_hand(self, use_mob: &mut UseMob<'_>, expected: &[u8]) -> bool {
        let (Some(player), Some(mob)) = (use_mob.player, use_mob.mob) else {
            return false;
        };
        // SAFETY: the handles and saved stack are borrowed for this call.
        unsafe {
            (self.0.consume_opposite_hand)(
                use_mob.world.raw(),
                player.raw(),
                mob.raw(),
                use_mob.stack.raw(),
                abi::Str::new(expected),
            )
        }
    }

    /// Read the native name of an admitted mob variant component.
    pub fn variant(self, entity: Entity<'_>, component: &str) -> Option<String> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the native entity and the synchronous sink are borrowed.
        unsafe { (self.0.variant)(entity.raw(), s(component), sink) }
            .then_some(data)
            .and_then(|bytes| String::from_utf8(bytes).ok())
    }
}

unsafe extern "C" fn tick(world: abi::WorldRef, native: abi::EntityRef) {
    guard("native mob tick", (), || {
        if let (Some(callback), Some(world), Some(entity)) =
            (TICK.get(), World::borrowed(world), Entity::borrowed(native))
        {
            callback(world, entity);
        }
    });
}
