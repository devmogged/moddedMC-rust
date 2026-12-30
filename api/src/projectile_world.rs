//! Native dispenser actions and TNT priming.
use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, Entity},
    interaction::Stack,
    player_transactions::StackEdit,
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

#[derive(Clone, Copy)]
pub struct NamedActors(&'static abi::NamedProjectilesV3);

pub fn require_named_actors() -> Result<NamedActors, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published version-three table.
    unsafe { require_interface(abi::NAMED_PROJECTILES, 3) }.map(NamedActors)
}

impl NamedActors {
    pub fn register_physical<F: ProjectileFactory>(
        self,
        registry: &mut Registry<'_>,
        kind: &str,
        width: f32,
        height: f32,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registry and kind are borrowed through registration.
        RegistrationError::from_code(unsafe {
            (self.0.register_physical)(registry.reg, s(kind), width, height, default_payload::<F>)
        })?;
        // SAFETY: registry and kind are borrowed through registration.
        RegistrationError::from_code(unsafe {
            (self.0.base.on_summon)(registry.reg, s(kind), summon_payload::<F>)
        })
    }

    /// Attach a registered identity to a transactionally placed or legacy actor.
    pub fn assign(self, actor: Entity<'_>, kind: &str) -> bool {
        // SAFETY: actor and kind are borrowed for this call.
        unsafe { (self.0.assign)(actor.raw(), s(kind)) }
    }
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
        NamedProjectiles(&self.0.base).register::<F>(registry, kind, width, height)?;
        // SAFETY: registry and kind are borrowed for registration.
        RegistrationError::from_code(unsafe {
            (self.0.on_summon)(registry.reg, s(kind), summon_payload::<F>)
        })
    }
}

#[derive(Clone, Copy)]
pub struct ActorProjectileContact(&'static abi::ActorProjectileContactV1);

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum EntityImpact {
    Rejected,
    Accepted,
    Continue,
}

pub fn require_actor_contact() -> Result<ActorProjectileContact, InterfaceUnavailable> {
    // SAFETY: this is the published actor projectile contact table.
    unsafe { require_interface(abi::ACTOR_PROJECTILE_CONTACT, 1) }.map(ActorProjectileContact)
}

impl ActorProjectileContact {
    /// Nearest native collider or unavailable cell in front of the projectile.
    pub fn sweep(
        self,
        world: World<'_>,
        from: [f64; 3],
        to: [f64; 3],
    ) -> Option<abi::ActorProjectileSweep> {
        let mut contact = std::mem::MaybeUninit::uninit();
        // SAFETY: the world is borrowed and the host initializes output on true.
        unsafe {
            (self.0.sweep)(
                world.raw(),
                abi::Vec3(from),
                abi::Vec3(to),
                contact.as_mut_ptr(),
            )
            .then(|| contact.assume_init())
        }
    }

    pub fn block(
        self,
        projectile: Entity<'_>,
        owner: Option<i32>,
        arrow: bool,
        block: Pos,
        point: [f64; 3],
    ) -> bool {
        // SAFETY: projectile is borrowed for the call.
        unsafe {
            (self.0.block)(
                projectile.raw(),
                owner.unwrap_or(-1),
                arrow,
                block,
                abi::Vec3(point),
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn entity(
        self,
        projectile: Entity<'_>,
        owner: Entity<'_>,
        target: Entity<'_>,
        point: [f64; 3],
        damage: f32,
        arrow: bool,
        piercing: bool,
    ) -> Option<EntityImpact> {
        // SAFETY: all entity handles are borrowed for the call.
        match unsafe {
            (self.0.entity)(
                projectile.raw(),
                owner.raw(),
                target.raw(),
                abi::Vec3(point),
                damage,
                arrow,
                piercing,
            )
        } {
            0 => Some(EntityImpact::Rejected),
            1 => Some(EntityImpact::Accepted),
            2 => Some(EntityImpact::Continue),
            _ => None,
        }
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

/// Whether a native saved arrow has a distinct carrier, color or ammunition kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowAmmunition {
    Plain,
    Distinct,
}

#[derive(Clone, Copy, Debug)]
pub enum NativeArrowPickup {
    Disallowed,
    Allowed,
    CreativeOnly,
}

pub struct NativeArrowShot<'a> {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub ammunition: &'a [u8],
    pub weapon: Option<&'a [u8]>,
    /// Multiplier for the arrow's native base damage, before impact velocity.
    pub damage_multiplier: f64,
    pub pickup: NativeArrowPickup,
}

#[derive(Clone, Copy)]
pub struct NativeArrows(&'static abi::ProjectileWorldV3);

pub fn require_native_arrows() -> Result<NativeArrows, InterfaceUnavailable> {
    content::require()?;
    entities::require()?;
    // SAFETY: v3 identifies the complete native-arrow table.
    unsafe { require_interface(abi::PROJECTILE_WORLD, 3) }.map(NativeArrows)
}

impl NativeArrows {
    pub fn ammunition_kind(self, ammunition: &[u8]) -> Option<ArrowAmmunition> {
        // SAFETY: the saved stack remains borrowed for the call.
        match unsafe { (self.0.arrow_ammo_kind)(abi::Str::new(ammunition)) } {
            0 => Some(ArrowAmmunition::Plain),
            1 => Some(ArrowAmmunition::Distinct),
            _ => None,
        }
    }

    /// Spawn an arrow with native flight, collisions, effects and pickup.
    /// The caller still owns its ammunition and weapon payments.
    pub fn spawn(
        self,
        world: World<'_>,
        shooter: Entity<'_>,
        shot: &NativeArrowShot<'_>,
    ) -> Option<i32> {
        let shot = abi::NativeArrowShot {
            position: abi::Vec3(shot.position),
            velocity: abi::Vec3(shot.velocity),
            ammunition: abi::Str::new(shot.ammunition),
            weapon: abi::Str::new(shot.weapon.unwrap_or_default()),
            damage_multiplier: shot.damage_multiplier,
            pickup: match shot.pickup {
                NativeArrowPickup::Disallowed => 0,
                NativeArrowPickup::Allowed => 1,
                NativeArrowPickup::CreativeOnly => 2,
            },
        };
        // SAFETY: all handles, descriptor and stack bytes are borrowed through return.
        let id =
            unsafe { (self.0.spawn_native_arrow)(world.raw(), shooter.raw(), &raw const shot) };
        (id >= 0).then_some(id)
    }
}

#[derive(Clone, Copy)]
pub struct NativeSplash(&'static abi::ProjectileWorldV4);

pub struct NativeSplashShot<'a> {
    pub position: [f64; 3],
    pub direction: [f64; 3],
    /// Complete saved stack for one `minecraft:splash_potion`.
    pub stack: &'a [u8],
    pub speed: f64,
    pub uncertainty: f64,
}

pub fn require_native_splash() -> Result<NativeSplash, InterfaceUnavailable> {
    content::require()?;
    entities::require()?;
    // SAFETY: version four identifies the complete native splash table.
    unsafe { require_interface(abi::PROJECTILE_WORLD, 4) }.map(NativeSplash)
}

impl NativeSplash {
    /// Start an ordinary owned splash projectile. The native carrier controls flight,
    /// block/entity contact, dilution and persistence. The caller owns any stack debit.
    pub fn throw_potion(
        self,
        world: World<'_>,
        shooter: Entity<'_>,
        shot: &NativeSplashShot<'_>,
    ) -> Option<i32> {
        let shot = abi::NativeSplashShot {
            position: abi::Vec3(shot.position),
            direction: abi::Vec3(shot.direction),
            stack: abi::Str::new(shot.stack),
            speed: shot.speed,
            uncertainty: shot.uncertainty,
        };
        // SAFETY: all handles, descriptor and stack bytes are borrowed through return.
        let id = unsafe { (self.0.throw_splash)(world.raw(), shooter.raw(), &raw const shot) };
        (id >= 0).then_some(id)
    }
}

#[derive(Clone, Copy)]
pub struct ProjectileCells(&'static abi::ProjectileWorldV5);

pub fn require_cells() -> Result<ProjectileCells, InterfaceUnavailable> {
    content::require()?;
    entities::require()?;
    // SAFETY: version five is the complete additive contact table.
    unsafe { require_interface(abi::PROJECTILE_WORLD, 5) }.map(ProjectileCells)
}

impl ProjectileCells {
    /// An observation, not a block edit. Native owner, spawn protection, border
    /// and mob-grief rules decide whether this actual projectile may interact.
    /// None means a stale/wrong-world projectile or an unloaded destination.
    pub fn contact(
        self,
        world: World<'_>,
        projectile: Entity<'_>,
        position: Pos,
    ) -> Option<abi::ProjectileCellContact> {
        let mut state = abi::ProjectileCellContact::default();
        // SAFETY: all handles and the output are borrowed for this synchronous call.
        unsafe { (self.0.cell_contact)(world.raw(), projectile.raw(), position, &raw mut state) }
            .then_some(state)
    }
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
        unsafe {
            ((&raw const (*self.0.ptr).block_impact).read())(
                projectile.raw(),
                block,
                abi::Vec3(point),
            )
        }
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
#[derive(Clone, Copy)]
pub struct DispenseMobs(&'static abi::DispenseMobsV1);

/// Select a saved mob and placement point from a dispenser's exact stack.
pub trait DispenseMob {
    fn plan(
        world: World<'_>,
        pos: Pos,
        face: u8,
        stack: &[u8],
    ) -> Option<(&'static str, Vec<u8>, [f64; 3])>;
}

pub fn require_dispense_mobs() -> Result<DispenseMobs, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published dispenser-mob transaction table.
    unsafe { require_interface(abi::DISPENSE_MOBS, 1) }.map(DispenseMobs)
}

impl DispenseMobs {
    /// Register a planner. The host consumes one selected item and publishes the mob.
    pub fn register<B: DispenseMob>(
        self,
        registry: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn plan<B: DispenseMob>(
            world: abi::WorldRef,
            pos: Pos,
            face: u8,
            stack: abi::Str,
            context: *mut std::ffi::c_void,
            emit: abi::EmitDispensedMob,
        ) -> bool {
            crate::guard("dispense mob", false, || {
                let Some(world) = World::borrowed(world) else {
                    return false;
                };
                // SAFETY: the host borrows the stack through this callback.
                let Some((kind, mob, at)) = B::plan(world, pos, face, unsafe { stack.bytes() })
                else {
                    return false;
                };
                // SAFETY: the emitter and all payloads remain live for the call.
                unsafe { emit(context, s(kind), abi::Str::new(&mob), abi::Vec3(at)) }
            })
        }
        // SAFETY: the registration and item ID are borrowed.
        RegistrationError::from_code(unsafe { (self.0.register)(registry.reg, s(item), plan::<B>) })
    }
}

pub trait DispenseBehaviour {
    fn dispense(world: World<'_>, position: Pos, facing: u8, stack: &[u8]) -> u8;
}

/// A registered target owns all dispenser attempts, including failed ones.
#[derive(Clone, Copy)]
pub struct DispenseTarget(&'static abi::DispenseTargetV1);

pub fn require_dispense_target() -> Result<DispenseTarget, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published complete V1 table.
    unsafe { require_interface(abi::DISPENSE_TARGET, 1) }.map(DispenseTarget)
}

pub trait DispenseTargetBehaviour {
    fn dispense(action: TargetDispense<'_>);
}

pub struct TargetDispense<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    pub stack: &'a [u8],
    event: &'a abi::DispenseTargetEvent,
}

impl TargetDispense<'_> {
    /// Compare the target's exact entity and selected native stack before publication.
    /// Empty replacement bytes mean the selected stack was exhausted or broken.
    pub fn compare(
        &self,
        snapshot: &content::EntitySnapshot,
        replacement_entity: &[u8],
        replacement_stack: &[u8],
    ) -> bool {
        if self.state != snapshot.state {
            return false;
        }
        let edit = abi::ContentEntityEdit {
            position: self.position,
            state: snapshot.state,
            incarnation: snapshot.incarnation,
            expected: abi::Str::new(&snapshot.nbt),
            replacement: abi::Str::new(replacement_entity),
        };
        // SAFETY: the event, transaction and all descriptors are borrowed synchronously.
        unsafe {
            (self.event.compare)(
                self.event.transaction,
                &edit,
                abi::Str::new(replacement_stack),
            )
        }
    }
}

impl DispenseTarget {
    pub fn register<B: DispenseTargetBehaviour>(
        self,
        registry: &mut Registry<'_>,
        block: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn dispatch<B: DispenseTargetBehaviour>(
            event: *const abi::DispenseTargetEvent,
        ) {
            crate::guard("dispense target", (), || {
                // SAFETY: the host borrows the event and exact stack for the callback.
                let Some(event) = (unsafe { event.as_ref() }) else {
                    return;
                };
                let Some(world) = World::borrowed(event.world) else {
                    return;
                };
                B::dispense(TargetDispense {
                    world,
                    position: event.position,
                    state: event.state,
                    // SAFETY: the exact stack bytes remain valid for this synchronous callback.
                    stack: unsafe { event.stack.bytes() },
                    event,
                });
            });
        }
        // SAFETY: the registrar and block identifier are borrowed for registration.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, s(block), dispatch::<B>)
        })
    }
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

    pub fn require_clear_piercing(self) -> Result<(), InterfaceUnavailable> {
        self.1
            .and_then(|api| api.upto(std::mem::offset_of!(abi::ProjectileWorldV2, clear_piercing)))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:projectile_world.clear_piercing",
                version: 2,
            })
    }

    /// Disable multi-target piercing on a live native arrow or trident.
    pub fn clear_piercing(self, projectile: crate::entities::Entity<'_>) -> bool {
        let Some(api) = self
            .1
            .and_then(|api| api.upto(std::mem::offset_of!(abi::ProjectileWorldV2, clear_piercing)))
        else {
            return false;
        };
        // SAFETY: the table prefix was checked and the entity is borrowed for the call.
        unsafe { ((&raw const (*api).clear_piercing).read())(projectile.raw()) }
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

/// A native projectile with ordinary physics and optional named-root mod NBT.
pub struct VanillaSpawn<'a> {
    pub kind: &'a str,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub data: Option<(&'a str, &'a [u8])>,
}

impl VanillaSpawn<'_> {
    fn raw(&self) -> abi::VanillaProjectileSpawn {
        let (key, data) = self.data.unwrap_or(("", &[]));
        abi::VanillaProjectileSpawn {
            kind: s(self.kind),
            position: abi::Vec3(self.position),
            velocity: abi::Vec3(self.velocity),
            data_key: s(key),
            data: abi::Str::new(data),
        }
    }
}

#[derive(Clone, Copy)]
pub struct JournaledItemLaunch(&'static abi::JournaledProjectileLaunchV3);

pub fn require_journaled_item_launch() -> Result<JournaledItemLaunch, InterfaceUnavailable> {
    // SAFETY: this is the published v3 table, including the selected-hand appearance.
    unsafe { require_interface(abi::JOURNALED_PROJECTILE_LAUNCH, 3) }.map(JournaledItemLaunch)
}

impl JournaledItemLaunch {
    /// Pay from the selected hand as before and render its exact one-count item in
    /// flight. Only the Snowball carrier supports this; the visual is never an item drop.
    pub fn consume_hand(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &mut Stack<'_>,
        count: u8,
        shot: &VanillaSpawn<'_>,
    ) -> bool {
        let Some(expected) = stack.read() else {
            return false;
        };
        let shot = shot.raw();
        // SAFETY: the staged hand and descriptor borrows last through settlement.
        unsafe {
            (self.0.consume_hand_with_display)(
                world.raw(),
                player.raw(),
                stack.raw(),
                abi::Str::new(&expected),
                count,
                &raw const shot,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct JournaledVanillaLaunch(&'static abi::JournaledProjectileLaunchV2);

pub fn require_journaled_vanilla_launch() -> Result<JournaledVanillaLaunch, InterfaceUnavailable> {
    // SAFETY: this is the complete published v2 table.
    unsafe { require_interface(abi::JOURNALED_PROJECTILE_LAUNCH, 2) }.map(JournaledVanillaLaunch)
}

impl JournaledVanillaLaunch {
    /// Consume from the exact staged hand and publish the native projectile asynchronously.
    /// Creative hands are compared but exempt from the debit.
    pub fn consume_hand(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &mut Stack<'_>,
        count: u8,
        shot: &VanillaSpawn<'_>,
    ) -> bool {
        let Some(expected) = stack.read() else {
            return false;
        };
        let shot = shot.raw();
        // SAFETY: all handles and descriptors remain borrowed throughout settlement.
        unsafe {
            (self.0.consume_hand)(
                world.raw(),
                player.raw(),
                stack.raw(),
                abi::Str::new(&expected),
                count,
                &raw const shot,
            )
        }
    }
}

/// One exact native rocket from a real stationary or mounted item payment.
#[derive(Clone, Copy)]
pub struct MachineFireworks(&'static abi::MachineFireworksV1);

pub fn require_machine_fireworks() -> Result<MachineFireworks, InterfaceUnavailable> {
    // SAFETY: this is the complete v1 table of the paid machine capability.
    unsafe { crate::require_interface(abi::MACHINE_FIREWORKS, 1) }.map(MachineFireworks)
}

impl MachineFireworks {
    /// Pay one exact rocket from bounded same-world owner cells, borrowing the
    /// unchanged machine itself as a guard. The outlet chooses the spawn cell,
    /// not the flight direction. The caller owns resource accounting.
    pub fn place(
        self,
        world: World<'_>,
        site: (crate::Pos, u32, u8),
        payment: &[crate::multi_entity_cas::Participant<'_>],
        rocket: &[u8],
    ) -> bool {
        let (position, state, face) = site;
        if face >= 6 || rocket.is_empty() {
            return false;
        }
        let Some(cells) = crate::multi_entity_cas::encode_participants(payment) else {
            return false;
        };
        let site = abi::StationaryRocketSite {
            position,
            state,
            face,
        };
        // SAFETY: the actual outlet, cell snapshots and stack are borrowed synchronously.
        unsafe {
            (self.0.place)(
                world.raw(),
                &raw const site,
                cells.as_ptr(),
                cells.len(),
                abi::Str::new(rocket),
            )
        }
    }

    /// Pay the real mounted archive while staging the native angled shot.
    /// Supply the actual activation cell, the transformed unit face and one
    /// exact rocket; retain caller-owned placement/admission and post-payment cues.
    pub fn mounted(
        self,
        world: World<'_>,
        activation: crate::Pos,
        face: [f64; 3],
        rocket: &[u8],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        if rocket.is_empty() || archive.expected.is_none() {
            return false;
        }
        let archive = crate::block_output::raw_archive(archive);
        // SAFETY: the owner archive descriptor and native stack are borrowed synchronously.
        unsafe {
            (self.0.mounted)(
                world.raw(),
                activation,
                abi::Vec3(face),
                &raw const archive,
                abi::Str::new(rocket),
            )
        }
    }
}

/// One exact ownerless vanilla output whose payment is a mounted inventory archive.
#[derive(Clone, Copy)]
pub struct MountedNativeDispensing(&'static abi::MountedNativeDispensingV1);

pub fn require_mounted_native_dispensing() -> Result<MountedNativeDispensing, InterfaceUnavailable>
{
    // SAFETY: the named version identifies the complete mounted output table.
    unsafe { crate::require_interface(abi::MOUNTED_NATIVE_DISPENSING, 1) }
        .map(MountedNativeDispensing)
}

pub struct MountedDispenseSite {
    pub activation: crate::Pos,
    pub normal: [f64; 3],
    pub carrier_motion: [f64; 3],
}

impl MountedDispenseSite {
    fn raw(self) -> abi::MountedDispenseSite {
        abi::MountedDispenseSite {
            activation: self.activation,
            normal: abi::Vec3(self.normal),
            carrier_motion: abi::Vec3(self.carrier_motion),
        }
    }
}

impl MountedNativeDispensing {
    /// Stage exactly one Splash Potion, Lingering Potion, snowball, fire charge,
    /// or primed TNT after the real mounted owner inventory can pay. The caller owns
    /// container admission; the Host emits the native cue only on payment.
    pub fn dispense(
        self,
        world: World<'_>,
        site: MountedDispenseSite,
        unit: &[u8],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        if unit.is_empty() || archive.expected.is_none() {
            return false;
        }
        let site = site.raw();
        let archive = crate::block_output::raw_archive(archive);
        // SAFETY: the actual outlet, stack and exact archive bytes are borrowed synchronously.
        unsafe {
            (self.0.dispense)(
                world.raw(),
                &raw const site,
                &raw const archive,
                abi::Str::new(unit),
            )
        }
    }
}

/// Exact registered egg dispatch on the same paid, owner-bound mounted outlet.
#[derive(Clone, Copy)]
pub struct MountedSpawnEggs(&'static abi::MountedNativeDispensingV2);

pub fn require_mounted_spawn_eggs() -> Result<MountedSpawnEggs, InterfaceUnavailable> {
    // SAFETY: the named version identifies the complete v2 mounted output table.
    unsafe { require_interface(abi::MOUNTED_NATIVE_DISPENSING, 2) }.map(MountedSpawnEggs)
}

impl MountedSpawnEggs {
    /// A mere `_spawn_egg` suffix or data component cannot register a creature.
    pub fn recognizes(self, item: &str) -> bool {
        // SAFETY: the identifier is borrowed for the call.
        unsafe { (self.0.is_spawn_egg)(s(item)) }
    }

    /// Spawn one real creature from a fully described, funded archive change.
    /// An accepting receiver transfers the egg itself, so callers must check
    /// its actual outlet container before requesting an open-outlet spawn.
    pub fn spawn(
        self,
        world: World<'_>,
        site: MountedDispenseSite,
        unit: &[u8],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        if unit.is_empty() || archive.expected.is_none() {
            return false;
        }
        let site = site.raw();
        let archive = crate::block_output::raw_archive(archive);
        // SAFETY: the actual outlet, stack and exact archive bytes are borrowed synchronously.
        unsafe {
            (self.0.spawn_egg)(
                world.raw(),
                &raw const site,
                &raw const archive,
                abi::Str::new(unit),
            )
        }
    }
}

/// A lease-controlled native projectile that owns its mod state across saves.
pub struct StatefulSpawn<'a> {
    pub kind: &'a str,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub state: &'a [u8],
}

impl StatefulSpawn<'_> {
    fn raw(&self) -> abi::StatefulProjectileSpawn {
        abi::StatefulProjectileSpawn {
            kind: s(self.kind),
            position: abi::Vec3(self.position),
            velocity: abi::Vec3(self.velocity),
            state: abi::Str::new(self.state),
        }
    }
}

#[derive(Clone, Copy)]
pub struct ProjectileState(&'static abi::ProjectileStateV1);

pub fn require_state() -> Result<ProjectileState, InterfaceUnavailable> {
    // SAFETY: this is the published complete version-one table.
    unsafe { require_interface(abi::PROJECTILE_STATE, 1) }.map(ProjectileState)
}

pub trait ResumeProjectile {
    /// Called once on the first native tick after admission or reload, before the lease expires.
    fn resume(world: World<'_>, projectile: Entity<'_>, state: &[u8]);
}

impl ProjectileState {
    pub fn register_resume<B: ResumeProjectile>(
        self,
        reg: &mut Registry<'_>,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn resume<B: ResumeProjectile>(
            world: abi::WorldRef,
            entity: abi::EntityRef,
            state: abi::Str,
        ) {
            let (Some(world), Some(entity)) = (World::borrowed(world), Entity::borrowed(entity))
            else {
                return;
            };
            // SAFETY: the state is borrowed for the synchronous callback.
            crate::guard("resume controlled projectile", (), || {
                B::resume(world, entity, unsafe { state.bytes() })
            });
        }
        // SAFETY: the registrar is borrowed for the call and the callback is static.
        RegistrationError::from_code(unsafe { (self.0.register_resume)(reg.reg, resume::<B>) })
    }

    pub fn spawn(
        self,
        world: World<'_>,
        mod_id: &str,
        owner: Option<i32>,
        shot: &StatefulSpawn<'_>,
    ) -> Option<i32> {
        let shot = shot.raw();
        // SAFETY: the world, ID and descriptor are borrowed for the call.
        let id =
            unsafe { (self.0.spawn)(world.raw(), s(mod_id), owner.unwrap_or(-1), &raw const shot) };
        (id >= 0).then_some(id)
    }

    pub fn set_state(self, projectile: Entity<'_>, state: &[u8]) -> bool {
        // SAFETY: the entity and state are borrowed for the call.
        unsafe { (self.0.set_state)(projectile.raw(), abi::Str::new(state)) }
    }

    pub fn compare_hand(
        self,
        world: World<'_>,
        mod_id: &str,
        player: Entity<'_>,
        stack: &mut Stack<'_>,
        edit: StackEdit<'_>,
        shots: &[StatefulSpawn<'_>],
    ) -> bool {
        if !(1..=abi::MAX_PROJECTILE_BATCH).contains(&shots.len()) {
            return false;
        }
        let shots: Vec<_> = shots.iter().map(StatefulSpawn::raw).collect();
        // SAFETY: all handles, saved images and descriptors are borrowed for the call.
        unsafe {
            (self.0.compare_hand)(
                world.raw(),
                s(mod_id),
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
