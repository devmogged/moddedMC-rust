//! Native dispenser actions and TNT priming.
use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    entities::Entity,
    require_interface, s,
};

#[derive(Clone, Copy)]
pub struct ProjectileWorld(
    crate::InterfacePrefix<abi::ProjectileWorldV1>,
    Option<crate::InterfacePrefix<abi::ProjectileWorldV2>>,
);

#[derive(Clone, Copy)]
pub struct ProjectileContext(crate::InterfacePrefix<abi::ProjectileWorldV2>);

#[derive(Clone, Copy)]
pub struct NamedProjectiles(&'static abi::NamedProjectilesV1);

/// Produce a mod-owned payload for the named type's fresh ownerless spawn.
pub trait ProjectileFactory {
    fn default_payload(kind: &str, position: [f64; 3]) -> Option<Vec<u8>>;
}

pub fn require_named() -> Result<NamedProjectiles, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published named-projectile table.
    unsafe { require_interface(abi::NAMED_PROJECTILES, 1) }.map(NamedProjectiles)
}

impl NamedProjectiles {
    /// Register a namespaced projectile backed by this mod's native actor callback.
    pub fn register<F: ProjectileFactory>(
        self,
        registry: &mut Registry<'_>,
        kind: &str,
        width: f32,
        height: f32,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn default_payload<F: ProjectileFactory>(
            kind: abi::Str,
            position: abi::Vec3,
            sink: abi::Sink,
        ) -> bool {
            crate::guard("projectile factory", false, || {
                // SAFETY: the host borrows the ID and sink for the call.
                let Some(data) = F::default_payload(unsafe { kind.str() }, position.0) else {
                    return false;
                };
                if data.is_empty() || data.len() > abi::MAX_ENTITY_DATA_BYTES {
                    return false;
                }
                // SAFETY: the sink copies the payload synchronously.
                unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&data)) };
                true
            })
        }
        // SAFETY: registry and kind are borrowed for registration.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, s(kind), width, height, default_payload::<F>)
        })
    }

    /// Spawn a registered projectile in a loaded chunk. Pass an empty payload for
    /// the ownerless factory default, or the complete mod payload for a launch.
    pub fn spawn(
        self,
        world: World<'_>,
        kind: &str,
        uuid: [u8; 16],
        position: [f64; 3],
        data: &[u8],
    ) -> bool {
        let spawn = abi::NamedProjectileSpawn {
            world: world.raw(),
            kind: s(kind),
            uuid,
            position: abi::Vec3(position),
            data: abi::Str::new(data),
        };
        // SAFETY: all settings and borrowed bytes live through the call.
        unsafe { (self.0.spawn)(&raw const spawn) }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ArrowStacks {
    pub ammunition: Vec<u8>,
    pub weapon: Option<Vec<u8>>,
}

pub fn require_context() -> Result<ProjectileContext, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published version-two table.
    unsafe {
        crate::InterfacePrefix::require(
            abi::PROJECTILE_WORLD,
            2,
            std::mem::offset_of!(abi::ProjectileWorldV2, firework_payload),
        )
    }
    .map(ProjectileContext)
}

impl ProjectileContext {
    /// Apply native block-specific effects and the land event for an accepted
    /// non-border block contact from a controlled sweep with effects disabled.
    pub fn block_impact(self, projectile: Entity<'_>, block: Pos, point: [f64; 3]) -> bool {
        // SAFETY: the projectile is borrowed for the call.
        unsafe { ((&raw const (*self.0.ptr).block_impact).read())(projectile.raw(), block, abi::Vec3(point)) }
    }

    /// Read the original native arrow's saved ammunition and optional weapon.
    pub fn arrow_stacks(self, arrow: Entity<'_>) -> Option<ArrowStacks> {
        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
            // SAFETY: the output and bytes are borrowed during this synchronous call.
            let fields = unsafe { &mut *ctx.cast::<[Option<Vec<u8>>; 2]>() };
            if let Some(field) = usize::try_from(key).ok().and_then(|i| fields.get_mut(i)) {
                *field = Some(unsafe { value.bytes() }.to_vec());
            }
        }
        let mut fields: [Option<Vec<u8>>; 2] = [None, None];
        let sink = abi::Sink {
            ctx: (&raw mut fields).cast(),
            put: collect,
        };
        // SAFETY: the arrow and sink are borrowed for the call.
        if !unsafe { ((&raw const (*self.0.ptr).arrow_stacks).read())(arrow.raw(), sink) } {
            return None;
        }
        let [ammunition, weapon] = fields;
        Some(ArrowStacks {
            ammunition: ammunition?,
            weapon,
        })
    }

    /// Apply native ammunition effects after an accepted controlled-arrow hit.
    /// This does not inflict the base damage, dispatch a second impact or remove the arrow.
    pub fn arrow_post_hurt(self, arrow: Entity<'_>, target: Entity<'_>) -> bool {
        // SAFETY: both entities are borrowed for the call.
        unsafe { ((&raw const (*self.0.ptr).arrow_post_hurt).read())(arrow.raw(), target.raw()) }
    }
    /// Spawn a leased arrow from native saved ammunition and weapon stacks.
    /// Empty ammunition selects a plain arrow. The caller still owns the inventory debit.
    pub fn spawn_controlled_arrow(
        self,
        world: World<'_>,
        owner: Option<i32>,
        position: [f64; 3],
        velocity: [f64; 3],
        ammunition: Option<&[u8]>,
        weapon: Option<&[u8]>,
    ) -> Option<i32> {
        // SAFETY: all handles and stack bytes are borrowed for the call.
        let id = unsafe {
            ((&raw const (*self.0.ptr).spawn_controlled_arrow).read())(
                world.raw(),
                owner.unwrap_or(-1),
                abi::Vec3(position),
                abi::Vec3(velocity),
                abi::Str::new(ammunition.unwrap_or_default()),
                abi::Str::new(weapon.unwrap_or_default()),
            )
        };
        (id >= 0).then_some(id)
    }
}

pub fn require() -> Result<ProjectileWorld, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: the original version-one table ends after spawn_ownerless_controlled.
    unsafe {
        crate::InterfacePrefix::require(
            abi::PROJECTILE_WORLD,
            1,
            size_of::<abi::ProjectileWorldV1>(),
        )
    }
    .map(|base| {
        // SAFETY: this is the version-two table with the appended firework field.
        let payload = unsafe {
            crate::InterfacePrefix::lookup(
                abi::PROJECTILE_WORLD,
                2,
                size_of::<abi::ProjectileWorldV2>(),
            )
        };
        ProjectileWorld(base, payload)
    })
}

/// A registered content item's dispenser action. The stack is an immutable saved stack.
/// Return zero to fail; otherwise return the exact number consumed. Do not access the
/// firing dispenser's inventory from this callback.
pub trait DispenseBehaviour {
    fn dispense(world: World<'_>, position: Pos, facing: u8, stack: &[u8]) -> u8;
}

impl ProjectileWorld {
    /// Register an action for an item already staged by this mod. Facing uses the
    /// vanilla direction IDs: down, up, north, south, west, east (0 through 5).
    pub fn register_dispense<B: DispenseBehaviour>(
        self,
        registry: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn callback<B: DispenseBehaviour>(
            world: abi::WorldRef,
            position: Pos,
            facing: u8,
            stack: abi::Str,
        ) -> u8 {
            let Some(world) = World::borrowed(world) else {
                return 0;
            };
            // SAFETY: the host borrows the saved stack for this synchronous call.
            crate::guard("dispenser action", 0, || {
                B::dispense(world, position, facing, unsafe { stack.bytes() })
            })
        }
        // SAFETY: the registrar and ID are borrowed for the call; callback is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).register_dispense).read())(
                registry.reg,
                s(item),
                callback::<B>,
            )
        })
    }

    /// Replace a loaded TNT block with native primed TNT. Fuse is measured in ticks.
    pub fn prime_tnt(
        self,
        world: World<'_>,
        position: Pos,
        fuse: u32,
        igniter: Option<i32>,
    ) -> bool {
        // SAFETY: the world handle is borrowed from the current callback.
        unsafe {
            ((&raw const (*self.0.ptr).prime_tnt).read())(
                world.raw(),
                position,
                fuse,
                igniter.unwrap_or(-1),
            )
        }
    }

    pub fn require_firework_payload(self) -> Result<(), InterfaceUnavailable> {
        self.1.map(|_| ()).ok_or(InterfaceUnavailable {
            name: "moddedmc:projectile_world.firework_payload",
            version: 2,
        })
    }

    /// Apply a firework stack's native area damage and optional attached-entity damage.
    pub fn firework_payload(
        self,
        world: World<'_>,
        source: i32,
        owner: Option<i32>,
        attached: Option<i32>,
        stack: &[u8],
    ) -> bool {
        let Some(api) = self.1 else {
            return false;
        };
        // SAFETY: the field is size checked and the world and stack are borrowed.
        unsafe {
            ((&raw const (*api.ptr).firework_payload).read())(
                world.raw(),
                source,
                owner.unwrap_or(-1),
                attached.unwrap_or(-1),
                abi::Str::new(stack),
            )
        }
    }

    /// Spawn a leased native projectile with no owner, for dispenser-like sources.
    pub fn spawn_ownerless_controlled(
        self,
        world: World<'_>,
        kind: &str,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> Option<i32> {
        // SAFETY: the world and kind are borrowed for the call.
        let id = unsafe {
            ((&raw const (*self.0.ptr).spawn_ownerless_controlled).read())(
                world.raw(),
                s(kind),
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        };
        (id >= 0).then_some(id)
    }
}
