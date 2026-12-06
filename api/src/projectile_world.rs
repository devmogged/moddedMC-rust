//! Native dispenser actions and TNT priming.
use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    entities::Entity,
    interaction::Stack,
    player_transactions::StackEdit,
    require_interface, s,
};

#[derive(Clone, Copy)]
pub struct ProjectileWorld(&'static abi::ProjectileWorldV1);

#[derive(Clone, Copy)]
pub struct ProjectileContext(&'static abi::ProjectileWorldV2);

#[derive(Clone, Copy)]
pub struct NamedProjectiles(&'static abi::NamedProjectilesV1);

/// Produce a mod-owned payload for the named type's fresh ownerless spawn.
pub trait ProjectileFactory {
    fn default_payload(kind: &str, position: [f64; 3]) -> Option<Vec<u8>>;

    /// Translate the named type's release NBT into its own saved actor payload.
    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        Self::default_payload(kind, summon.position())
    }
}

#[derive(Clone, Copy)]
pub struct Summon<'a>(&'a abi::ProjectileSummon);

impl Summon<'_> {
    pub fn position(self) -> [f64; 3] {
        self.0.position.0
    }

    pub fn motion(self) -> [f64; 3] {
        self.0.motion.0
    }

    /// Canonical binary NBT for types that need structured fields.
    pub fn nbt(&self) -> &[u8] {
        // SAFETY: the host borrows the canonical bytes for the callback.
        unsafe { self.0.nbt.bytes() }
    }

    pub fn number(self, key: &str) -> Option<f64> {
        let mut value = 0.;
        // SAFETY: the context and output are borrowed for the synchronous call.
        unsafe { (self.0.number)(self.0.nbt_context, s(key), &raw mut value) }.then_some(value)
    }

    pub fn uuid(self, key: &str) -> Option<[u8; 16]> {
        let mut value = [0; 16];
        // SAFETY: the context and output are borrowed for the synchronous call.
        unsafe { (self.0.uuid)(self.0.nbt_context, s(key), &raw mut value) }.then_some(value)
    }
}

#[derive(Clone, Copy)]
pub struct NamedProjectileCommands(&'static abi::NamedProjectilesV2);

pub fn require_named_commands() -> Result<NamedProjectileCommands, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published version-two table.
    unsafe { require_interface(abi::NAMED_PROJECTILES, 2) }.map(NamedProjectileCommands)
}

fn emit_factory_payload(payload: Option<Vec<u8>>, sink: abi::Sink) -> bool {
    let Some(data) = payload else { return false };
    if data.is_empty() || data.len() > abi::MAX_ENTITY_DATA_BYTES {
        return false;
    }
    // SAFETY: the host's sink copies the payload synchronously.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&data)) };
    true
}

impl NamedProjectileCommands {
    /// Choose an optional pack model variant and identify its vanilla fallback display.
    /// The companion hides the display only while it has the replacement model.
    pub fn set_presentation(
        self,
        projectile: Entity<'_>,
        variant: &str,
        fallback: Option<i32>,
    ) -> bool {
        // SAFETY: the projectile and variant are borrowed for this call.
        unsafe { (self.0.set_presentation)(projectile.raw(), s(variant), fallback.unwrap_or(-1)) }
    }

    /// Register the type with an additional factory for explicit command NBT.
    pub fn register<F: ProjectileFactory>(
        self,
        registry: &mut Registry<'_>,
        kind: &str,
        width: f32,
        height: f32,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn summon_payload<F: ProjectileFactory>(
            kind: abi::Str,
            summon: *const abi::ProjectileSummon,
            sink: abi::Sink,
        ) -> bool {
            crate::guard("projectile summon factory", false, || {
                // SAFETY: the host borrows all inputs for the callback.
                let (kind, summon) = unsafe { (kind.str(), &*summon) };
                emit_factory_payload(F::summon_payload(kind, Summon(summon)), sink)
            })
        }
        NamedProjectiles(&self.0.base).register::<F>(registry, kind, width, height)?;
        // SAFETY: registry and kind are borrowed for registration.
        RegistrationError::from_code(unsafe {
            (self.0.on_summon)(registry.reg, s(kind), summon_payload::<F>)
        })
    }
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
                emit_factory_payload(F::default_payload(unsafe { kind.str() }, position.0), sink)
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
    unsafe { require_interface(abi::PROJECTILE_WORLD, 2) }.map(ProjectileContext)
}

impl ProjectileContext {
    /// Apply native block-specific effects and the land event for an accepted
    /// non-border block contact from a controlled sweep with effects disabled.
    pub fn block_impact(self, projectile: Entity<'_>, block: Pos, point: [f64; 3]) -> bool {
        // SAFETY: the projectile is borrowed for the call.
        unsafe { (self.0.block_impact)(projectile.raw(), block, abi::Vec3(point)) }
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
        if !unsafe { (self.0.arrow_stacks)(arrow.raw(), sink) } {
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
        unsafe { (self.0.arrow_post_hurt)(arrow.raw(), target.raw()) }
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
            (self.0.spawn_controlled_arrow)(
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
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::PROJECTILE_WORLD, 1) }.map(ProjectileWorld)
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
            (self.0.register_dispense)(registry.reg, s(item), callback::<B>)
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
        unsafe { (self.0.prime_tnt)(world.raw(), position, fuse, igniter.unwrap_or(-1)) }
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
            (self.0.spawn_ownerless_controlled)(
                world.raw(),
                s(kind),
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        };
        (id >= 0).then_some(id)
    }
}

/// A native controlled projectile with a stable, caller-chosen UUID.
pub struct ControlledSpawn<'a> {
    pub uuid: [u8; 16],
    pub kind: &'a str,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
}

#[derive(Clone, Copy)]
pub struct JournaledLaunch(&'static abi::JournaledProjectileLaunchV1);

pub fn require_journaled_launch() -> Result<JournaledLaunch, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 table.
    unsafe { require_interface(abi::JOURNALED_PROJECTILE_LAUNCH, 1) }.map(JournaledLaunch)
}

impl JournaledLaunch {
    /// Commit an exact staged hand-stack edit and queue a batch of fresh UUIDs.
    /// The projectiles appear asynchronously. Resolve them by UUID and renew
    /// their ordinary controlled leases as soon as they are live.
    pub fn compare_hand(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &mut Stack<'_>,
        edit: StackEdit<'_>,
        shots: &[ControlledSpawn<'_>],
    ) -> bool {
        if !(1..=abi::MAX_BLOCK_BREAK_DROPS).contains(&shots.len()) {
            return false;
        }
        let shots: Vec<_> = shots
            .iter()
            .map(|shot| abi::ControlledProjectileSpawn {
                uuid: shot.uuid,
                kind: s(shot.kind),
                position: abi::Vec3(shot.position),
                velocity: abi::Vec3(shot.velocity),
            })
            .collect();
        // SAFETY: the two images, descriptors and live handles are borrowed for this call.
        unsafe {
            (self.0.compare_hand)(
                world.raw(),
                player.raw(),
                stack.raw(),
                abi::Str::new(edit.expected),
                abi::Str::new(edit.replacement),
                shots.as_ptr(),
                shots.len(),
            )
        }
    }
}
