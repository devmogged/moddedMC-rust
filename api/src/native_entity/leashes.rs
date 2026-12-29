//! Native actor leash operations and their owned shear callback.

use std::sync::OnceLock;

use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, entities::Entity, guard};

use super::{LeashHolder, Leashes, OnLeashShear};

static SHEAR_CALLBACK: OnceLock<OnLeashShear> = OnceLock::new();

impl Leashes {
    pub fn require_fence_actions(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ActorLeashesV1,
                attach_fence_exact
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:actor_leashes.fence_actions",
                version: 1,
            })
    }

    pub fn require_shear(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ActorLeashesV1, on_shear))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:actor_leashes.on_shear",
                version: 1,
            })
    }

    /// Register after the actor kind. True clears its saved record as the native
    /// link is cut. Return false to leave both intact. This callback must not
    /// block or call the host.
    pub fn on_shear(
        self,
        registry: &mut Registry<'_>,
        key: &str,
        callback: OnLeashShear,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ActorLeashesV1, on_shear))
            .ok_or(RegistrationError::InvalidDefinition)?;
        SHEAR_CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table reaches this slot and the key and registry are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_shear).read())(
                registry.reg,
                abi::Str::from(key),
                dispatch_leash_shear,
            )
        })
    }

    /// Live native connection, independent of the mod's saved rope target.
    pub fn holder(self, actor: Entity<'_>) -> Option<LeashHolder> {
        // SAFETY: the actor is borrowed for this call.
        LeashHolder::from_raw(unsafe { ((&raw const (*self.0.ptr).holder).read())(actor.raw()) })
    }

    pub fn attach(self, actor: Entity<'_>, expected: LeashHolder, holder: i32) -> bool {
        // SAFETY: the actor is borrowed for this call.
        unsafe { ((&raw const (*self.0.ptr).attach).read())(actor.raw(), expected.raw(), holder) }
    }

    pub fn attach_fence(self, actor: Entity<'_>, expected: LeashHolder, pos: abi::Pos) -> bool {
        // SAFETY: the actor is borrowed for this call.
        unsafe {
            ((&raw const (*self.0.ptr).attach_fence).read())(actor.raw(), expected.raw(), pos)
        }
    }

    /// Attach at the active post, requiring the supplied knot if present.
    /// Optional entity data is published with the live transfer. Returns the canonical knot ID.
    pub fn attach_fence_exact(
        self,
        actor: Entity<'_>,
        expected: LeashHolder,
        pos: abi::Pos,
        knot: Option<i32>,
        saved: Option<(&str, &[u8])>,
    ) -> Option<i32> {
        let table = self.0.upto(std::mem::offset_of!(
            abi::ActorLeashesV1,
            attach_fence_exact
        ))?;
        if knot.is_some_and(|id| id <= 0) {
            return None;
        }
        let (key, data) = saved.map_or((abi::Str::EMPTY, abi::Str::EMPTY), |(key, data)| {
            (abi::Str::new(key.as_bytes()), abi::Str::new(data))
        });
        // SAFETY: the table reaches this slot and all handles and bytes are borrowed.
        let id = unsafe {
            ((&raw const (*table).attach_fence_exact).read())(
                actor.raw(),
                expected.raw(),
                pos,
                knot.unwrap_or(abi::LEASH_NONE),
                key,
                data,
            )
        };
        (id > 0).then_some(id)
    }

    pub fn detach(self, actor: Entity<'_>, expected: LeashHolder, drop_lead: bool) -> bool {
        // SAFETY: the actor is borrowed for this call.
        unsafe {
            ((&raw const (*self.0.ptr).detach).read())(actor.raw(), expected.raw(), drop_lead)
        }
    }

    /// Snapshot the exact fence knot and nearby actors held by it or the player.
    pub fn fence_actors(
        self,
        player: Entity<'_>,
        pos: abi::Pos,
        reach: f64,
    ) -> Option<(Option<i32>, Vec<i32>)> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ActorLeashesV1, fence_actors))?;
        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, id: u64, _: abi::Str) {
            // SAFETY: the caller owns the Vec and borrows it for this call.
            unsafe { (&mut *ctx.cast::<Vec<i32>>()).push(id as i32) };
        }
        let mut actors = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut actors).cast(),
            put: collect,
        };
        // SAFETY: the table reaches this slot and the player and sink are borrowed.
        let knot =
            unsafe { ((&raw const (*table).fence_actors).read())(player.raw(), pos, reach, sink) };
        (knot >= 0).then_some(((knot > 0).then_some(knot), actors))
    }

    /// True claims the click for native transfer. False leaves the world untouched.
    /// During a pre-use ray callback for this player and post, this replaces the
    /// native fence leash fallback while leaving other item use available.
    pub fn bind_fence_mobs(self, player: Entity<'_>, pos: abi::Pos, knot: Option<i32>) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(abi::ActorLeashesV1, bind_fence_mobs))
        else {
            return false;
        };
        // SAFETY: the table reaches this slot and the player is borrowed.
        unsafe {
            ((&raw const (*table).bind_fence_mobs).read())(
                player.raw(),
                pos,
                knot.unwrap_or(abi::LEASH_NONE),
            )
        }
    }
}

unsafe extern "C" fn dispatch_leash_shear(
    saved: abi::Str,
    holder_uuid: *const [u8; 16],
    knot: *const abi::Pos,
) -> bool {
    guard("actor leash shear", false, || {
        // SAFETY: the host borrows the UUID, optional knot and NBT through the callback.
        let (Some(callback), Some(uuid)) = (SHEAR_CALLBACK.get(), unsafe { holder_uuid.as_ref() })
        else {
            return false;
        };
        // SAFETY: the remaining callback arguments share the UUID's lifetime.
        let (saved, knot) = unsafe { (saved.bytes(), knot.as_ref().copied()) };
        callback(saved, *uuid, knot)
    })
}
